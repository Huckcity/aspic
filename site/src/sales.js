// Turning a paid Checkout Session into an Aspic licence key, remembering it, and mailing it.
// KV (LICENCES):
//   p:<licence id>       {id, session, e, h, iat, k, pi}   one purchase; no plain email address is stored
//   b:<email hash>       [licence id, …]                   lets a buyer get their keys again from their address
//   pi:<payment_intent>  licence id                        a refund finds the licence it revokes
//   revoked              [licence id, …]                   refunded keys (GET /api/licence/revoked)
//   sent:<session>       1                                 the key email goes once per purchase
//   rl:<bucket>          count                             lost-key form rate limit

import { importPrivateKey, payloadFor, signLicence, emailHash } from './licence.js';
import { secret, getSession, unpaidReason, buyerEmail, verifyStripeSignature, kindOf } from './stripe.js';

const FROM = { email: 'licence@aspic.algd.store', name: 'Aspic' };
const REPLY_TO = 'adam@algd.store';
export const KIND_NAME = { pro: 'Aspic Pro', commercial: 'Aspic Commercial licence' };

export async function keyFor(payload, env) {
  const pk = await secret(env, 'LICENCE_SIGNING_KEY');
  if (!pk) throw Object.assign(new Error('The licence service is not configured yet.'), { status: 500 });
  return signLicence(payload, await importPrivateKey(pk));
}

export async function claim(sessionId, env, fetchFn = fetch) {
  const s = await getSession(sessionId, env, fetchFn);
  const why = unpaidReason(s, env);
  if (why) throw Object.assign(new Error(why), { status: kindOf(s, env) ? 402 : 403 });
  const email = buyerEmail(s);
  const payload = await payloadFor({ source: s.id, email, iat: s.created, kind: kindOf(s, env) });
  return { key: await keyFor(payload, env), payload, email };
}

async function remember(env, s, payload) {
  if (!env.LICENCES) return;
  const rec = { id: payload.id, session: s.id, e: payload.e, h: payload.h, iat: payload.iat, k: payload.k, pi: s.payment_intent || '' };
  await env.LICENCES.put(`p:${payload.id}`, JSON.stringify(rec));
  const ids = JSON.parse((await env.LICENCES.get(`b:${payload.h}`)) || '[]');
  if (!ids.includes(payload.id)) ids.push(payload.id);
  await env.LICENCES.put(`b:${payload.h}`, JSON.stringify(ids));
  if (s.payment_intent) await env.LICENCES.put(`pi:${s.payment_intent}`, payload.id);
}

const esc = (s) => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

export function keyEmail(keys, origin) {
  const many = keys.length > 1;
  const lines = keys.flatMap((k) => [`${KIND_NAME[k.payload.k] || 'Aspic'}:`, k.key, `(licence ${k.payload.id}, issued ${new Date(k.payload.iat * 1000).toISOString().slice(0, 10)})`, '']);
  const text = [
    many ? 'Here are your Aspic licence keys.' : 'Thank you for buying Aspic. Here is your licence key.',
    '',
    ...lines,
    `To use it in the browser, open ${origin}/#key=${keys[0].key} or paste the key under "Enter your key".`,
    'For the command line and library, keep this email: the key is your proof of licence.',
    '',
    `Lost this email? Get the key again at ${origin}/lost`,
    'Questions: reply to this email.',
  ].join('\n');
  const html = `<div style="font-family:system-ui,sans-serif;font-size:16px;line-height:1.55;color:#1c1a16;max-width:640px">
<p>${many ? 'Here are your Aspic licence keys.' : 'Thank you for buying Aspic. Here is your licence key.'}</p>
${keys.map((k) => `<p><b>${esc(KIND_NAME[k.payload.k] || 'Aspic')}</b></p><pre style="white-space:pre-wrap;word-break:break-all;background:#191712;color:#f2ece0;padding:14px 16px;border-radius:8px;font-size:13px;border-left:3px solid #b9771a">${esc(k.key)}</pre>`).join('')}
<p><a href="${origin}/#key=${encodeURIComponent(keys[0].key)}">Open Aspic with this key</a>. It is checked in your own browser; nothing phones home.</p>
<p>Lost this email? <a href="${origin}/lost">Get the key again</a>.</p></div>`;
  return { subject: many ? 'Your Aspic licence keys' : 'Your Aspic licence key', text, html };
}

export async function sendKeys(env, to, keys, origin) {
  if (!env.EMAIL) return false; // no mail binding (sandbox): the claim page shows the key
  const m = keyEmail(keys, origin);
  await env.EMAIL.send({ to, from: FROM, replyTo: REPLY_TO, subject: m.subject, text: m.text, html: m.html });
  return true;
}

export async function webhook(request, env, origin, fetchFn = fetch) {
  const raw = await request.text();
  const whsec = await secret(env, 'STRIPE_WEBHOOK_SECRET');
  if (!(await verifyStripeSignature(raw, request.headers.get('stripe-signature'), whsec))) return { status: 400, body: 'bad signature' };
  const event = JSON.parse(raw);
  const live = String(env.LIVEMODE) === 'true';
  if (Boolean(event.livemode) !== live) return { status: 200, body: 'ignored: other mode' };
  const o = event.data?.object || {};
  if (event.type === 'checkout.session.completed' || event.type === 'checkout.session.async_payment_succeeded') {
    if (!kindOf(o, env)) return { status: 200, body: 'ignored: other product' };
    if (!['paid', 'no_payment_required'].includes(o.payment_status)) return { status: 200, body: 'ignored: not paid yet' };
    const s = await getSession(o.id, env, fetchFn);
    if (unpaidReason(s, env)) return { status: 200, body: 'ignored: not paid' };
    const email = buyerEmail(s);
    const payload = await payloadFor({ source: s.id, email, iat: s.created, kind: kindOf(s, env) });
    const key = await keyFor(payload, env);
    await remember(env, s, payload);
    if (email && env.LICENCES && !(await env.LICENCES.get(`sent:${s.id}`))) {
      if (await sendKeys(env, email, [{ key, payload }], origin)) await env.LICENCES.put(`sent:${s.id}`, '1');
    }
    return { status: 200, body: `issued ${payload.id}` };
  }
  if (event.type === 'charge.refunded' && o.refunded && o.payment_intent && env.LICENCES) {
    const id = await env.LICENCES.get(`pi:${o.payment_intent}`);
    if (!id) return { status: 200, body: 'ignored: no licence for that payment' };
    const revoked = JSON.parse((await env.LICENCES.get('revoked')) || '[]');
    if (!revoked.includes(id)) revoked.push(id);
    await env.LICENCES.put('revoked', JSON.stringify(revoked));
    return { status: 200, body: `revoked ${id}` };
  }
  return { status: 200, body: 'ignored' };
}

export async function lost(email, ip, env, origin) {
  const addr = String(email || '').trim();
  if (!/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(addr) || addr.length > 254) return { ok: false, message: 'That does not look like an email address.' };
  if (!env.LICENCES) return { ok: true };
  const hour = Math.floor(Date.now() / 3600000);
  const h = await emailHash(addr);
  for (const bucket of [`rl:ip:${ip}:${hour}`, `rl:em:${h}:${hour}`]) {
    const n = Number((await env.LICENCES.get(bucket)) || 0);
    if (n >= (bucket.startsWith('rl:ip') ? 10 : 3)) return { ok: false, message: 'Too many tries. Wait an hour.' };
    await env.LICENCES.put(bucket, String(n + 1), { expirationTtl: 3700 });
  }
  const ids = JSON.parse((await env.LICENCES.get(`b:${h}`)) || '[]');
  const keys = [];
  for (const id of ids) {
    const rec = JSON.parse((await env.LICENCES.get(`p:${id}`)) || 'null');
    if (!rec) continue;
    const payload = { v: 1, p: 'aspic', k: rec.k || 'pro', id: rec.id, e: rec.e, h: rec.h, iat: rec.iat };
    keys.push({ key: await keyFor(payload, env), payload });
  }
  if (keys.length) await sendKeys(env, addr, keys, origin);
  return { ok: true };
}

export async function revokedList(env) {
  return env.LICENCES ? JSON.parse((await env.LICENCES.get('revoked')) || '[]') : [];
}
