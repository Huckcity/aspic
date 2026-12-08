// The Aspic site: the browser converter and product page (static assets),
// plus selling: /buy/<kind> -> Stripe, /claim -> key, /lost, /api/stripe.
import { claim, lost, webhook, revokedList } from './sales.js';
import { claimPage, failPage, lostPage } from './pages.js';
import { SESSION_RE, secret } from './stripe.js';

const plain = (s, status = 200) => new Response(s, { status, headers: { 'content-type': 'text/plain; charset=utf-8' } });

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.hostname === 'www.aspic.dev') return Response.redirect(`https://aspic.dev${url.pathname}${url.search}`, 301);
    const path = url.pathname.replace(/\/+$/, '') || '/';
    const origin = url.origin;
    if (path === '/pricing') return Response.redirect(`${origin}/#pricing`, 301);
    if (path === '/docs') return Response.redirect(`${origin}/#cli`, 301);
    // the CLI's --help names this URL
    if (path === '/commercial') return Response.redirect(`${origin}/#pricing`, 301);
    if (path === '/buy/pro' || path === '/buy/commercial') {
      const links = JSON.parse(env.PAYMENT_LINK_URLS || '{}');
      const to = links[path.slice(5)];
      if (!to) return plain('Buying is not open yet.', 503);
      const u = new URL(to);
      const ref = url.searchParams.get('ref') || '';
      if (/^[a-z0-9-]{1,40}$/.test(ref)) u.searchParams.set('client_reference_id', ref);
      return new Response(null, { status: 302, headers: { location: u.toString(), 'cache-control': 'no-store' } });
    }
    if (path === '/claim') {
      const sid = url.searchParams.get('session_id') || '';
      if (!SESSION_RE.test(sid)) return failPage(400, 'The link is missing its checkout session. Use the link from your payment confirmation, or get your key by email.');
      try {
        return claimPage(await claim(sid, env));
      } catch (e) {
        return failPage(e.status || 500, e.status ? e.message : 'Something went wrong. Refresh, or get your key by email.', url.pathname + url.search);
      }
    }
    if (path === '/lost') {
      if (request.method === 'POST') {
        const form = await request.formData().catch(() => null);
        const email = String(form?.get('email') || '');
        try {
          const r = await lost(email, request.headers.get('cf-connecting-ip') || 'local', env, origin);
          return r.ok ? lostPage({ done: true, email }) : lostPage({ message: r.message, email });
        } catch {
          return lostPage({ message: 'We could not send the email just now. Try again shortly.', email });
        }
      }
      return lostPage();
    }
    if (path === '/api/stripe' && request.method === 'POST') {
      try {
        const r = await webhook(request, env, origin);
        return plain(r.body, r.status);
      } catch (e) {
        return plain(`error: ${e.message}`, 500);
      }
    }
    if (path === '/api/health') {
      // presence only, never values: what a sale needs to issue and mail a key
      const has = { stripe_key: !!(await secret(env, 'STRIPE_KEY')), webhook_secret: !!(await secret(env, 'STRIPE_WEBHOOK_SECRET')), signing_key: !!(await secret(env, 'LICENCE_SIGNING_KEY')), mail: !!env.EMAIL, kv: !!env.LICENCES, live: String(env.LIVEMODE) === 'true' };
      return Response.json({ ok: Object.values(has).every(Boolean), ...has }, { headers: { 'cache-control': 'no-store' } });
    }
    if (path === '/api/licence/revoked') {
      return Response.json({ revoked: await revokedList(env) }, { headers: { 'cache-control': 'public, max-age=600' } });
    }
    const res = await env.ASSETS.fetch(request);
    // the converter needs cross-origin isolation off; wasm is served with the right type by assets
    return res;
  },
};
