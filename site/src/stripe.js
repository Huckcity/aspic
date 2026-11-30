// The Stripe side of selling Aspic: reading a Checkout Session, and checking webhook signatures.
// The Stripe key is the ALGD restricted organisation key (Checkout Sessions read) from the account's Secrets Store,
// sent with Stripe-Context naming the ALGD account. Locally and in tests, plain env vars override every secret.

export const SESSION_RE = /^cs_(test|live)_[A-Za-z0-9]{10,200}$/;

/** A secret from a plain var (tests, wrangler dev) or its Secrets Store binding (`<NAME>_STORE`). */
export async function secret(env, name) {
  if (env[name]) return env[name];
  const store = env[`${name}_STORE`];
  if (!store) return '';
  try {
    return (await store.get()) || '';
  } catch {
    return '';
  }
}

export async function getSession(sessionId, env, fetchFn = fetch) {
  const key = await secret(env, 'STRIPE_KEY');
  if (!key) throw Object.assign(new Error('The licence service is not configured yet.'), { status: 500 });
  const api = env.STRIPE_API || 'https://api.stripe.com';
  const res = await fetchFn(`${api}/v1/checkout/sessions/${encodeURIComponent(sessionId)}`, {
    headers: { Authorization: `Bearer ${key}`, 'Stripe-Version': '2024-06-20', ...(env.STRIPE_ACCOUNT ? { 'Stripe-Context': env.STRIPE_ACCOUNT } : {}) },
  });
  if (res.status === 404) throw Object.assign(new Error('We could not find that checkout session.'), { status: 404 });
  if (!res.ok) throw Object.assign(new Error('Stripe did not answer. Refresh in a minute.'), { status: 502 });
  return res.json();
}

/** Why a session can't have a key yet, or '' when it can. */
export function unpaidReason(s, env) {
  if (!kindOf(s, env)) return 'This checkout session is not for Aspic.';
  if (s.mode !== 'payment' || s.status !== 'complete' || !['paid', 'no_payment_required'].includes(s.payment_status))
    return 'This payment has not completed yet. If you were charged, refresh in a minute.';
  return '';
}

export const buyerEmail = (s) => (s.customer_details && s.customer_details.email) || s.customer_email || '';

const hex = (buf) => [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, '0')).join('');

/** Check a Stripe-Signature header over the raw body. Fails closed: no secret, no header, stale or wrong → false. */
export async function verifyStripeSignature(raw, header, whsec, nowSec = Math.floor(Date.now() / 1000), toleranceSec = 300) {
  if (!whsec || !header) return false;
  const parts = Object.fromEntries([]);
  const v1 = [];
  for (const kv of String(header).split(',')) {
    const i = kv.indexOf('=');
    if (i < 0) continue;
    const k = kv.slice(0, i).trim();
    const v = kv.slice(i + 1).trim();
    if (k === 'v1') v1.push(v);
    else parts[k] = v;
  }
  const t = Number(parts.t);
  if (!t || !v1.length || Math.abs(nowSec - t) > toleranceSec) return false;
  const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(whsec), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  const expected = hex(await crypto.subtle.sign('HMAC', key, new TextEncoder().encode(`${t}.${raw}`)));
  return v1.some((sig) => timingSafeEqual(sig, expected));
}

function timingSafeEqual(a, b) {
  if (a.length !== b.length) return false;
  let r = 0;
  for (let i = 0; i < a.length; i++) r |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return r === 0;
}

/** For tests: a valid Stripe-Signature header. */
export async function signForTest(raw, whsec, t = Math.floor(Date.now() / 1000)) {
  const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(whsec), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  return `t=${t},v1=${hex(await crypto.subtle.sign('HMAC', key, new TextEncoder().encode(`${t}.${raw}`)))}`;
}

/** Which licence a session buys: PAYMENT_LINKS maps payment link ids to 'pro' or 'commercial'. */
export function kindOf(s, env) {
  let links = {};
  try {
    links = typeof env.PAYMENT_LINKS === 'string' ? JSON.parse(env.PAYMENT_LINKS) : env.PAYMENT_LINKS || {};
  } catch {
    links = {};
  }
  return links[s.payment_link] || '';
}
