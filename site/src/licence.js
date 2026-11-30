// Aspic licence keys: Ed25519-signed, checked offline by the browser app and CLI.
//   UNP1.<base64url(JSON payload)>.<base64url(signature over "UNP1.<payload>")>
// Payload: { v:1, p:'aspic', k:'pro'|'commercial', id, e:'<masked email>', h:'<email hash>', iat:<unix seconds> }
// The app holds only the public key. The private key is in the local secrets store and the Cloudflare Secrets Store
// (ASPIC_LICENCE_SIGNING_KEY). Ed25519 is deterministic, so the same purchase always yields the same key: the claim
// page, the email and a lost-key resend all agree.

export const PREFIX = 'ASP1';

const enc = new TextEncoder();
const dec = new TextDecoder();

export const b64urlFromBytes = (bytes) => {
  let s = '';
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
};

export const bytesFromB64 = (s) => {
  try {
    const b = String(s).replace(/-/g, '+').replace(/_/g, '/');
    const bin = atob(b + '='.repeat((4 - (b.length % 4)) % 4));
    return Uint8Array.from(bin, (c) => c.charCodeAt(0));
  } catch {
    return null;
  }
};

const sha256 = async (text) => new Uint8Array(await crypto.subtle.digest('SHA-256', enc.encode(text)));

export async function importPrivateKey(pkcs8B64) {
  return crypto.subtle.importKey('pkcs8', bytesFromB64(pkcs8B64), { name: 'Ed25519' }, false, ['sign']);
}

export async function importPublicKey(rawB64url) {
  return crypto.subtle.importKey('raw', bytesFromB64(rawB64url), { name: 'Ed25519' }, false, ['verify']);
}

export async function signLicence(payload, privateKey) {
  const body = `${PREFIX}.${b64urlFromBytes(enc.encode(JSON.stringify(payload)))}`;
  const sig = new Uint8Array(await crypto.subtle.sign({ name: 'Ed25519' }, privateKey, enc.encode(body)));
  return `${body}.${b64urlFromBytes(sig)}`;
}

/** Strip what email clients and terminals add around a pasted key. */
export const cleanKey = (s) => String(s || '').replace(/[\s"'<>]/g, '');

/** Check a key against the public key. Returns { valid, payload, reason }. The app has its own copy of this logic. */
export async function verifyLicence(key, publicKey, revoked = []) {
  const parts = cleanKey(key).split('.');
  if (parts.length !== 3 || parts[0] !== PREFIX) return { valid: false, reason: 'This is not an Aspic licence key. It starts with ASP1.' };
  const payloadBytes = bytesFromB64(parts[1]);
  let payload;
  try {
    payload = JSON.parse(dec.decode(payloadBytes));
  } catch {
    return { valid: false, reason: 'The key is damaged. Copy it again in full.' };
  }
  const sig = bytesFromB64(parts[2]);
  if (!sig || sig.length !== 64) return { valid: false, reason: 'The key is damaged. Copy it again in full.' };
  const ok = await crypto.subtle.verify({ name: 'Ed25519' }, await importPublicKey(publicKey), sig, enc.encode(`${parts[0]}.${parts[1]}`));
  if (!ok) return { valid: false, reason: 'The key does not check out. Copy it again in full.' };
  if (payload.v !== 1 || payload.p !== 'aspic') return { valid: false, reason: 'This key is for a different product.' };
  if (revoked.includes(payload.id)) return { valid: false, reason: 'This key was refunded and no longer works.' };
  return { valid: true, payload, reason: '' };
}

/** A stable, non-reversible licence id from the Stripe Checkout Session id (or a label for complimentary keys). */
export async function licenceIdFor(source) {
  return b64urlFromBytes(await sha256(`aspic:${source}`)).slice(0, 16);
}

/** The buyer's email, hashed so the key can name a buyer without carrying their address. */
export async function emailHash(email) {
  return b64urlFromBytes(await sha256(`aspic-email:${String(email || '').trim().toLowerCase()}`)).slice(0, 22);
}

export function maskEmail(email) {
  if (!email || !email.includes('@')) return '';
  const [local, domain] = email.trim().split('@');
  const dot = domain.lastIndexOf('.');
  const tld = dot > 0 ? domain.slice(dot) : '';
  return `${local[0]}***@${domain[0]}***${tld}`;
}

/** The payload for one purchase. `source` is the Checkout Session id; `iat` the session's creation time. */
export async function payloadFor({ source, email, iat, kind = 'pro' }) {
  return { v: 1, p: 'aspic', k: kind, id: await licenceIdFor(source), e: maskEmail(email), h: await emailHash(email), iat };
}
