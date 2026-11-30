#!/usr/bin/env node
// Make the Aspic licence signing keypair. Run once:
//   node tools/keygen.mjs | secrets set ASPIC_LICENCE_SIGNING_KEY
// The private key (PKCS8, base64) goes to stdout only, so it lands in the encrypted secrets store and never on disk
// or a terminal. The public key (raw Ed25519, base64url) goes to stderr; it is public and lives in wrangler.jsonc
// and the app's packages/daemon/src/licence.ts.
if (process.stdout.isTTY) {
  console.error('Refusing to print a private key to a terminal. Pipe it: node tools/keygen.mjs | secrets set ASPIC_LICENCE_SIGNING_KEY');
  process.exit(1);
}
const kp = await crypto.subtle.generateKey({ name: 'Ed25519' }, true, ['sign', 'verify']);
const pub = Buffer.from(await crypto.subtle.exportKey('raw', kp.publicKey)).toString('base64url');
const priv = Buffer.from(await crypto.subtle.exportKey('pkcs8', kp.privateKey)).toString('base64');
console.error(`Public key: ${pub}`);
process.stdout.write(priv);
