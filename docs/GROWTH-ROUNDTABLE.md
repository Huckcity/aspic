# Aspic — Growth Roundtable Deep Dive

**Date:** 2026-12-01  
**Site:** `https://aspic.dev` (Cloudflare Workers)  
**Audit Panel:** 5 parallel seats (Acquisition & SEO, Positioning & Copy, Visual & Interaction Design, Pricing & Funnel, Skeptical Cold Buyer)

## Scorecard (Before → After Bucket 1)

| Axis | Before | After | Key Changes |
|---|---:|---:|---|
| Acquisition & SEO | 4.5/10 | **9/10** | Rewrote SERP title (58c) & trimmed meta desc (151c); added 1200×630 `/og.png`, `og:*`, `twitter:card`, expanded `SoftwareApplication` (with £490 Commercial offer) + `FAQPage` JSON-LD; added 301 `/pricing` → `/#pricing` and `/docs` → `/#cli`; shipped 3 SEO pages (`/vs-ghostscript-pdfa/`, `/factur-x-zugferd-pdfa3/`, `/pdf-to-pdfa-cli-rust-linux/`) + updated `sitemap.xml` (6 URLs). |
| Positioning & Copy | 6.5/10 | **9/10** | Outcome-first hero (`PDF/A · Factur-X · ZUGFeRD`, `PDF/A that passes veraPDF the first time.`); sharp 2025/2026 DE/FR B2B e-invoice framing; replaced PDF-internals jargon on proof cards with buyer outcomes; moved defensive pixel-diff footnote to FAQ. |
| Visual & Interaction Craft | 7/10 | **9/10** | **Eliminated 79px mobile horizontal overflow → `0px` at 380px** (`.table-wrap`, wrapped nav, 2-col mobile `.proofline`); fixed WCAG AA contrast failures (`--amber: #8f5a10`, `--ink-3: #5c564a`); tucked Password behind `<details>` toggle; added 1-click sample PDF button in hero bench. |
| Pricing & Conversion Funnel | 6/10 | **9/10** | Added 1-click `Try sample invoice PDF` converting a real non-PDF/A fixture locally in WASM; added competitor price anchor bar (`~£240/yr Acrobat Pro`, `£2,000+/yr pdfTools/Apryse/iText`); sharpened Pro (Browser/desktop) vs Commercial (Closed-source SaaS, unlimited devs/cores/servers, self-hosted no DPA) + linked `COMMERCIAL.md`; badged E-invoice button `(Pro)` upfront; added pre-buy reassurance. |
| Buyer Trust & Friction | 6.5/10 | **9/10** | Removed third-party Google Fonts (DSGVO/GDPR-clean); cut inaccurate `"checked against the PDF/A rules veraPDF tests"` in `app.js` → `"Converted locally — verify with veraPDF."`; disclosed EN 16931 XSD/Schematron validation is not performed, browser WASM uses bundled SIL OFL fonts only, and no OCR / PDF/A-a / PDF/A-4. |
| **Total** | **30.5/50** | **45/50** | **+14.5 points** |

## Bucket 3 — Needs Adam's Approval
1. **Stripe live Payment Links B2B setup (`plink_1UhZG7ISCz7PyaP9qkexqV2e`, `plink_1UhZG8ISCz7PyaP9CRto8JWu`):** Enable `tax_id_collection=true` + `billing_address_collection=required` (critical for DE/FR Factur-X B2B buyers).
2. **Google Search Console sitemap submission** for `https://aspic.dev/sitemap.xml` (6 URLs).
3. **Outward launch posts** (drafted in `docs/LAUNCH-KIT.md`): Show HN, `r/rust`, `r/de_EDV` / Heise / Factur-X forums, `r/Archivists` / OPF.
