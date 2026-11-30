# Aspic status

Aspic converts PDFs to PDF/A. veraPDF (the PDF Association's reference validator) is the judge for compliance. Fidelity is checked with poppler renders (RGB, 40 dpi, first 3 pages, % of pixels changed by >40 levels).

## Numbers (GovDocs1 sample, 1,039 real-world PDFs, PDF/A-2b)

| tool | veraPDF compliant | compliant and visually unchanged |
|---|---|---|
| Aspic (current) | 1032 (99.3%) | 789 (75.9%) |
| Ghostscript 10.07 `-dPDFA=2` | 932 (89.7%) | 556 (53.5%) (gray judge; rerun pending) |

All files whose fonts were already embedded render unchanged (290/290). Every other visual difference comes from fonts that were never embedded: the reference renderer substitutes its own font, and Aspic has to embed one.

## Remaining veraPDF failures (7)
- 002186: veraPDF misreads a CID CFF Symbol font (its original fails the same way)
- one each: name > 127 bytes, forbidden action, DeviceN colorants, non-UTF-8 font name, DeviceCMYK case, notdef

## How to run
- `cargo build --release`
- `uv run --with numpy bench/judge.py --corpus bench/corpus/govdocs --out bench/out/run`
- tools: veraPDF jars via Maven in bench/tools/vera (gitignored), GovDocs1 zips 001-004 from digitalcorpora

## Next
- PDF/A-1b, 3b (embedded files + Factur-X), 2u (ToUnicode everywhere)
- modern corpus (LibreOffice, Chrome, LaTeX, Word), pdf.js test corpus for robustness
- wasm web app, licence keys, product page, CI, release
