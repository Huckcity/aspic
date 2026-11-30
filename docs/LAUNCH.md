# Launch state (30 Nov 2026)

Live:
- Repo public: github.com/Huckcity/aspic (AGPL). Release v0.1.0 with five static binaries + SHA256SUMS (release.yml on `v*` tags).
- Site and licence service: https://aspic.algd.store (Worker `aspic-site`, site/). Health: /api/health (json ok).
- Stripe, ALGD account (acct_1UKO7rISCz7PyaP9), live:
  - Aspic Pro £79: product prod_Vj1IuD9w7MeNir, price price_1UhZG6ISCz7PyaP91Uhpw6NT, link plink_1UhZG7ISCz7PyaP9qkexqV2e
  - Aspic Commercial £490: product prod_Vj1Iwiv76f3CtJ, price price_1UhZG7ISCz7PyaP95l4LlcBf, link plink_1UhZG8ISCz7PyaP9CRto8JWu
  - Webhook we_1UhZGyISCz7PyaP9XdHB8xpC → https://aspic.algd.store/api/stripe (checkout.session.completed, async_payment_succeeded, charge.refunded); secret in the secrets store as ASPIC_STRIPE_WEBHOOK_SECRET and as Worker secret STRIPE_WEBHOOK_SECRET.
  - Worker reads Checkout Sessions with the ALGD restricted key from the account Secrets Store (ALGD_STRIPE_RESTRICTED).
- Key emails from licence@aspic.algd.store (Cloudflare Email Sending on the subdomain); Reply-To adam@algd.store.
- Factory estate.json entry `aspic`; Lookout watches the site and /api/health and names both payment links.

Still to do:
1. **aspic.dev**: the registration call was refused by the agent's safety classifier. Register it (Cloudflare Registrar, ~$8.20 first year), then: add `{ "pattern": "aspic.dev", "custom_domain": true }` to site/wrangler.jsonc, Email Routing hello@aspic.dev → Adam, switch canonical/README/homepage to aspic.dev. The licence service can stay on aspic.algd.store.
2. **crates.io**: no token in the secrets store. First publish needs one (`secrets set CARGO_TOKEN`), then configure trusted publishing for Huckcity/aspic release.yml and set repo variable PUBLISH_CRATES=true.
3. GSC property once aspic.dev exists.
