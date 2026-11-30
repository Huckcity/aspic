# Launch state (30 Nov 2026)

Live:
- Repo public: github.com/Huckcity/aspic (AGPL). Release v0.1.0 with five static binaries + SHA256SUMS (release.yml on `v*` tags).
- Site: https://aspic.dev (www redirects; also served on aspic.algd.store, which hosts the Stripe webhook). Worker `aspic-site`, site/. Health: /api/health (json ok). aspic.dev registered 30 Nov 2026, Cloudflare Registrar, auto-renew, zone e7ca01185ff70ca639fc3c1484d2cb28. GSC sc-domain:aspic.dev verified, sitemap submitted.
- Stripe, ALGD account (acct_1UKO7rISCz7PyaP9), live:
  - Aspic Pro £79: product prod_Vj1IuD9w7MeNir, price price_1UhZG6ISCz7PyaP91Uhpw6NT, link plink_1UhZG7ISCz7PyaP9qkexqV2e
  - Aspic Commercial £490: product prod_Vj1Iwiv76f3CtJ, price price_1UhZG7ISCz7PyaP95l4LlcBf, link plink_1UhZG8ISCz7PyaP9CRto8JWu
  - Webhook we_1UhZGyISCz7PyaP9XdHB8xpC → https://aspic.algd.store/api/stripe (checkout.session.completed, async_payment_succeeded, charge.refunded); secret in the secrets store as ASPIC_STRIPE_WEBHOOK_SECRET and as Worker secret STRIPE_WEBHOOK_SECRET.
  - Worker reads Checkout Sessions with the ALGD restricted key from the account Secrets Store (ALGD_STRIPE_RESTRICTED).
- Key emails from licence@aspic.dev (Cloudflare Email Sending; licence@aspic.algd.store is a fallback sender), Reply-To hello@aspic.dev. hello@ and support@aspic.dev forward to Adam (Email Routing). Payment links redirect to https://aspic.dev/claim.
- Factory estate.json entry `aspic`; Lookout watches the site and /api/health and names both payment links.

Still to do:
1. **crates.io**: no crates token in the secrets store, the GitHub repo secrets or cargo's login on this machine. With a token: `secrets run <NAME> -- sh -c 'CARGO_REGISTRY_TOKEN=$<NAME> cargo publish'`, then add a trusted publisher for Huckcity/aspic release.yml on crates.io and set repo variable PUBLISH_CRATES=true.
