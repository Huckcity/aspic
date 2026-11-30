// Licence pages (claim, lost key) on the site's stylesheet. No inline script.
import { KIND_NAME } from './sales.js';

const esc = (s) => String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

const head = (title) => `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex"><title>${esc(title)} · Aspic</title>
<link rel="icon" href="/favicon.svg" type="image/svg+xml"><link rel="stylesheet" href="/style.css"></head>
<body><div class="wrap">
<header class="top"><a class="brand" href="/"><span class="jar" aria-hidden="true"></span><b>Aspic</b></a><nav><a href="/#pricing">Pricing</a><a href="/lost">Lost your key?</a></nav></header>`;

const foot = `<footer><span>Aspic · archival PDF, checked by veraPDF</span><span><a href="/terms">Terms</a> · <a href="/privacy">Privacy</a></span></footer></div><script src="/claim.js" defer></script></body></html>`;

const HEADERS = {
  'content-type': 'text/html; charset=utf-8',
  'cache-control': 'no-store',
  'referrer-policy': 'no-referrer',
  'x-robots-tag': 'noindex',
  'x-content-type-options': 'nosniff',
  'content-security-policy': "default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
};
const html = (body, status = 200) => new Response(body, { status, headers: HEADERS });
const day = (unix) => new Date(unix * 1000).toISOString().slice(0, 10);

export function claimPage({ key, payload }) {
  const name = KIND_NAME[payload.k] || 'Aspic';
  return html(`${head('Your licence key')}
<section style="border:0;padding-top:40px">
<div class="eyebrow">Payment received</div>
<h2>Here is your ${esc(name)} key.</h2>
<p class="sub">Thank you. One click turns it on in this browser; keep the key for your other machines and for the command line. This page keeps working, so you can come back to it.</p>
<div class="specimen" style="margin-top:22px">
  <div class="stamp">Paid</div>
  <div class="name">${esc(name)}</div>
  <div class="meta">Licence ${esc(payload.id)} · ${esc(payload.e || '')} · issued ${esc(day(payload.iat))}</div>
  <textarea id="k" readonly spellcheck="false" style="width:100%;margin-top:12px;font:13px var(--mono);padding:10px;border:1px solid var(--rule);border-radius:6px;height:96px;background:#fff">${esc(key)}</textarea>
  <div class="actions">
    <a class="btn amber" id="usekey" href="/#key=${encodeURIComponent(key)}">Use it in this browser</a>
    <button type="button" class="btn ghost" data-copy="k">Copy key</button>
    <a class="note" download="aspic-licence.txt" href="data:text/plain;charset=utf-8,${encodeURIComponent(`${name} licence key\n\n${key}\n\nLicence ${payload.id}, issued ${day(payload.iat)}.\nLost it? /lost on the Aspic site.\n`)}">Save as a file</a>
  </div>
</div>
</section>
${foot}`);
}

const FAIL_TITLE = { 400: 'That link is incomplete', 402: 'The payment is still going through', 403: 'This checkout is for something else', 404: 'We could not find that checkout', 500: 'The licence service had a problem', 502: 'Stripe did not answer' };

export function failPage(status, message, retryUrl) {
  const retry = [402, 500, 502].includes(status);
  return html(`${head('Licence key')}
<section style="border:0;padding-top:40px"><div class="eyebrow">No key yet</div>
<h2>${esc(FAIL_TITLE[status] || 'We could not issue a key yet')}.</h2>
<p class="sub">${esc(message)}</p>
<p class="actions">${retry && retryUrl ? `<a class="btn amber" href="${esc(retryUrl)}">Try again</a> ` : ''}<a class="btn ghost" href="/lost">Get my key by email</a></p>
</section>
${foot}`, status);
}

export function lostPage({ message = '', done = false, email = '' } = {}) {
  return html(`${head('Get your licence key again')}
<section style="border:0;padding-top:40px"><div class="eyebrow">Lost your key?</div>
<h2>${done ? 'Check your email.' : 'Get your licence key again.'}</h2>
${done
    ? `<p class="sub">If <b>${esc(email)}</b> bought Aspic, its keys are on the way to that address now.</p>`
    : `<p class="sub">Type the email address you paid with. We'll send every Aspic key bought with it to that address.</p>
<form method="post" action="/lost" style="margin-top:18px;display:flex;gap:10px;flex-wrap:wrap"><input id="email" name="email" type="email" required autocomplete="email" value="${esc(email)}" placeholder="you@example.com" style="flex:1;min-width:240px"><button class="btn" type="submit">Send my key</button></form>
${message ? `<p class="note" role="alert" style="color:var(--rust)">${esc(message)}</p>` : ''}`}
</section>
${foot}`, message ? 400 : 200);
}
