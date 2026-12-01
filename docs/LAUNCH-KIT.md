# Aspic — Launch & Distribution Kit

> Ready-to-post drafts for Adam's approval. Nothing posted externally.

## 1. Hacker News (`Show HN`) / r/rust
**Title:** `Show HN: Aspic – Rust/WASM PDF to PDF/A converter (99.5% veraPDF pass vs Ghostscript's 89.7%)`  
**URL:** `https://aspic.dev/`

**First comment:**
Hi HN — Ghostscript's PDF/A recipe fails veraPDF on roughly 10% of real-world documents and often alters visual rendering or breaks searchable text. I wrote **Aspic** in Rust (compiles to a single static binary, Rust library, and browser WebAssembly):

- **Measured against veraPDF 1.28** on 1,039 GovDocs1 PDFs: **99.5%** pass (vs Ghostscript 10.07's 89.7%), 76.1% visually unchanged (vs 53.6%), at **0.07 s median per file**. On 1,108 broken pdf.js test PDFs: 93.4% vs 89.9%. Full breakdown: https://aspic.dev/vs-ghostscript-pdfa/
- **Zero-upload browser converter:** https://aspic.dev/ (click "Try sample invoice PDF" or drop your own — runs 100% locally in WASM, zero Google Fonts / third-party requests).
- **Factur-X / ZUGFeRD / XRechnung:** Embeds CII XML into PDF/A-3b with matching Factur-X XMP metadata (`aspic convert invoice.pdf --facturx factur-x.xml -o out.pdf`).

Honest limits: no OCR on scans, no accessible PDF/A-a structure trees or PDF/A-4, and XML embedding does not replace EN 16931 Schematron validation (run KoSIT/Mustangproject on your XML). Open source under AGPL-3.0, with one-off Pro (£79) and Commercial (£490) licences.

---

## 2. r/de_EDV / German & French E-Invoicing Communities
**Title:** `Lokaler PDF/A-3b & Factur-X / ZUGFeRD Konverter in Rust/WASM (kein Java, kein Ghostscript, kein Cloud-Upload)`

Für alle, die für die B2B-E-Rechnungspflicht PDFs in **veraPDF-konformes PDF/A-3b** mit eingebetteter Factur-X / ZUGFeRD / XRechnung CII-XML umwandeln müssen — ohne JVM oder per-Invoice-SaaS:

- **Aspic** (https://aspic.dev/factur-x-zugferd-pdfa3/): Ein einzelnes Rust-Binary für Linux/macOS/Windows oder lokal im Browser (WebAssembly, DSGVO-freundlich ohne Upload und ohne Google Fonts).
- **veraPDF 1.28 Benchmark:** 99,5 % Pass-Rate auf 1.039 GovDocs1-Dokumenten (vs. 89,7 % mit Ghostscript 10.07), Median 0,07 s pro Datei.
- **CLI:** `aspic convert invoice.pdf --facturx factur-x.xml -o e-invoice.pdf` (erkennt das Profil Minimum bis Extended / XRechnung automatisch und schreibt das Factur-X XMP-Schema).
- **Wichtiger Hinweis:** Aspic validiert kein EN-16931-XML/Schematron — dafür weiter KoSIT Validator oder Mustangproject nutzen. Open Source (AGPL-3.0), Pro £79 einmalig / Commercial £490 einmalig pro Produkt.
