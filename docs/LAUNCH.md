# Going live: what's ready and what needs approval

Ready and proven in the ALGD Tests sandbox (30 Nov 2026):
- Site Worker `aspic-site` (site/), browser converter (WebAssembly), product page, terms, privacy.
- Buy → Stripe Checkout → webhook → signed key on /claim → Pro unlocked in the browser → refund revokes the key.
- Licence signing key in the secrets store (ASPIC_LICENCE_SIGNING_KEY); public key in site/wrangler.jsonc; KV `aspic-licences`.

Needs Adam:
1. **Make Huckcity/aspic public** (AGPL source is the trust and discovery channel; README carries the benchmark).
2. **Register aspic.dev** (RDAP showed it free on 30 Nov 2026), Cloudflare zone, Email Routing for hello@aspic.dev, Email Sending onboarding for licence@aspic.dev.
3. **Live Stripe on the ALGD account**: products "Aspic Pro" £79 and "Aspic Commercial licence" £490 (one-off), payment links redirecting to https://aspic.dev/claim?session_id={CHECKOUT_SESSION_ID}, a webhook endpoint https://aspic.dev/api/stripe for checkout.session.completed, checkout.session.async_payment_succeeded, charge.refunded. Put the link ids/URLs in wrangler.jsonc vars, LIVEMODE "true", STRIPE_ACCOUNT the ALGD acct id, and the signing/webhook secrets in the account Secrets Store (same pattern as unpane-site).
4. Deploy: `site/build.sh && cd site && npx wrangler deploy`, then a sandbox-style read-back of the live link (stripe-live skill), GSC property + sitemap, Lookout uptime, factory estate.json entry.
5. Optional: crates.io publish (`cargo publish`), first tagged release (`git tag v0.1.0 && git push --tags` runs release.yml for five platforms).
