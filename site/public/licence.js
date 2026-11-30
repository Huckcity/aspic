// Aspic licence keys: ASP1.<base64url(JSON)>.<base64url(Ed25519 signature)>,
// checked here in the browser with the public key. Nothing is sent anywhere.
export const PUBLIC_KEY = '6mjv4pjIb-eXyhYxtJZRZ8VAMtHwWguNdgl-Avje0FU';
const dec = new TextDecoder();
const enc = new TextEncoder();

function bytes(s) {
  const b = String(s).replace(/-/g, '+').replace(/_/g, '/');
  const bin = atob(b + '='.repeat((4 - (b.length % 4)) % 4));
  return Uint8Array.from(bin, (c) => c.charCodeAt(0));
}

export async function verify(key) {
  const k = String(key || '').replace(/[\s"'<>]/g, '');
  const parts = k.split('.');
  if (parts.length !== 3 || parts[0] !== 'ASP1') return { valid: false, reason: 'An Aspic key starts with ASP1.' };
  let payload;
  try {
    payload = JSON.parse(dec.decode(bytes(parts[1])));
  } catch {
    return { valid: false, reason: 'The key is damaged. Copy it again in full.' };
  }
  try {
    const pub = await crypto.subtle.importKey('raw', bytes(PUBLIC_KEY), { name: 'Ed25519' }, false, ['verify']);
    const ok = await crypto.subtle.verify({ name: 'Ed25519' }, pub, bytes(parts[2]), enc.encode(`${parts[0]}.${parts[1]}`));
    if (!ok) return { valid: false, reason: 'The key does not check out. Copy it again in full.' };
  } catch {
    return { valid: false, reason: 'This browser cannot check Ed25519 signatures. Try a current Chrome, Firefox or Safari.' };
  }
  if (payload.v !== 1 || payload.p !== 'aspic') return { valid: false, reason: 'This key is for a different product.' };
  return { valid: true, payload, key: k };
}
