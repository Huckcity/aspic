# Aspic status (30 Nov 2026)

Converts PDFs to PDF/A-1b, 2b, 2u and 3b (with attachments and Factur-X/ZUGFeRD/XRechnung). Judged by veraPDF 1.28 on GovDocs1 (zips 001-004, 1,039 PDFs) and the pdf.js test suite (1,108 PDFs). Full numbers: docs/RESULTS.md; per file: docs/results-per-file.csv.

| | GovDocs1 | pdf.js |
|---|---|---|
| Aspic 2b passes veraPDF | 99.5% | 93.4% |
| Ghostscript 2b passes | 89.7% | 89.9% |
| Aspic passes + unchanged | 76.1% | 83.0% |
| Ghostscript passes + unchanged | 53.6% | 66.7% |

## Surfaces
- CLI `aspic convert` (batch folders, parallel, report JSON), Rust library, WebAssembly (`site/build.sh`).
- Site Worker in `site/`, live at https://aspic.dev: product page + browser converter, /buy/{pro,commercial}, /claim, /lost, /api/stripe, /api/licence/revoked. Sandbox purchase, claim, Pro unlock and refund-revoke proven 30 Nov 2026.
- CI: Linux/macOS/Windows tests + wasm build (green). release.yml builds five platforms on `v*` tags (not yet run).

## Rig
- veraPDF jars: `bench/tools/vera` via Maven (`mvn dependency:copy-dependencies` on org.verapdf.apps:greenfield-apps 1.28.1); Maven itself unpacked in bench/tools/maven.
- Corpora: GovDocs1 zips from digitalcorpora S3 into bench/corpus/govdocs; pdf.js `test/pdfs` sparse checkout into bench/corpus/pdfjs. Both gitignored.
- `bench/final.sh` reruns everything; `bench/summarize.py` prints the tables; `bench/look.py ORIG CONV` shows a visual diff; `bench/vcheck.py FILE` shows veraPDF failures.

## Known gaps (next work)
- DeviceN without Colorants (needs PostScript/sampled function evaluation to build Separations).
- Non-embedded CJK fonts without ToUnicode; non-embedded predefined CMaps outside PDF 1.7's list (need CMap data).
- Pages larger than 14,400 units (UserUnit scaling), transfer functions (could be applied to colours instead of dropped).
- FreeText and form-field appearance generation with text (currently border only).

## Launch
See docs/LAUNCH.md: public repo, aspic.dev, live Stripe, deploy.

## Community & Directory Listings (2026-12-02)

- `ocrmypdf/OCRmyPDF` issue #1803 (open, optional PDF/A backend): https://github.com/ocrmypdf/OCRmyPDF/issues/1803
- `py-pdf/awesome-pdf` PR #84 (open): https://github.com/py-pdf/awesome-pdf/pull/84

## OCRmyPDF plugin (3 Dec 2026)

`integrations/ocrmypdf/` is `ocrmypdf-aspic` (MIT): it answers OCRmyPDF's `generate_pdfa` hook with `aspic convert`. GovDocs1 zip 001 (284 PDFs), OCRmyPDF 17.14.2, veraPDF 1.28 2b: default `--pdfa-backend auto` 284/284 pass with the plugin vs 201/284 stock (Ghostscript 10.07.1). Per file: `integrations/ocrmypdf/bench/results-govdocs-001.csv`; rerun with `integrations/ocrmypdf/bench/run.sh`. Landing page: https://aspic.dev/ocrmypdf-pdfa-plugin/. PyPI: `pip install ocrmypdf-aspic` (0.1.0). `.github/workflows/ocrmypdf-plugin-release.yml` publishes on tag `ocrmypdf-aspic-v*` through trusted publishing (repo variable `PUBLISH_PYPI=true`).
