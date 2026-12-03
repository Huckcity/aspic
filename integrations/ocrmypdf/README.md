# ocrmypdf-aspic

An [OCRmyPDF](https://github.com/ocrmypdf/OCRmyPDF) plugin that makes the PDF/A with [Aspic](https://aspic.dev) instead of Ghostscript. Install it next to OCRmyPDF and every PDF/A that OCRmyPDF would have handed to Ghostscript goes through Aspic. OCR, metadata and optimisation work exactly as before.

```sh
# in the same environment as ocrmypdf (PyPI release pending: `pip install ocrmypdf-aspic` once it is up)
pip install "ocrmypdf-aspic @ git+https://github.com/Huckcity/aspic#subdirectory=integrations/ocrmypdf"
# and the aspic binary: a release from https://github.com/Huckcity/aspic/releases, or
cargo install aspic

ocrmypdf --output-type pdfa-2 scan.pdf archived.pdf
```

OCRmyPDF loads installed plugins by itself, so there is no flag to add. The log says `PDF/A-2b made by Aspic` when the plugin did the conversion. (In `auto` mode the line before it still ends in "using Ghostscript"; that is OCRmyPDF's wording for handing over to the PDF/A generator.)

## Results

GovDocs1 zip 001 ([digitalcorpora.org](https://digitalcorpora.org/corpora/file-corpora/files/)): all 284 PDFs, real US government documents. OCRmyPDF 17.14.2 ran with `--skip-text --ocr-engine none --output-type pdfa-2`, once without the plugin (Ghostscript 10.07.1) and once with it (Aspic 0.1.0). Every output was judged by [veraPDF](https://verapdf.org) 1.28 with the PDF/A-2b profile. "Unchanged" means the first three pages render the same before and after (poppler at 40 dpi, under 0.5% of pixels differing by more than 40 levels), the same test as Aspic's main benchmark.

| `--pdfa-backend` | Pipeline | Output written | Passes veraPDF | Passes and unchanged | Median s/file |
|---|---|---|---|---|---|
| `auto` (default) | OCRmyPDF + **ocrmypdf-aspic** | 284 | **284 (100%)** | 223 (78.5%) | 1.03 |
| `auto` (default) | OCRmyPDF | 273 | 201 (70.8%) | 110 (38.7%) | 1.24 |
| `ghostscript` | OCRmyPDF + **ocrmypdf-aspic** | 284 | **283 (99.6%)** | 222 (78.2%) | 0.97 |
| `ghostscript` | OCRmyPDF | 273 | 201 (70.8%) | 108 (38.0%) | 1.20 |

In `auto` mode OCRmyPDF first tries its own pikepdf repair and only calls the PDF/A generator when that is not enough; that happened for 280 of the 284 files. Per file: [`bench/results-govdocs-001.csv`](bench/results-govdocs-001.csv). Rerun: [`bench/run.sh`](bench/run.sh).

What the table does not hide:

- Without the plugin, OCRmyPDF refused 11 files (it asks for a different `--color-conversion-strategy`) and wrote 3 that it reported as not PDF/A. 69 of the files it did report as PDF/A fail veraPDF.
- With the plugin, OCRmyPDF exits with code 4 on 7 files, all of them with JPEG 2000 images its own output check cannot decode. The files are written and pass veraPDF. Six of those seven get the same exit code without the plugin.
- With `--pdfa-backend ghostscript`, one file (001390) fails five veraPDF rules after Aspic. In `auto` mode, where OCRmyPDF prepares the file first, the same file passes.
- Files grow when fonts that were never embedded get embedded. PDF/A requires it.
- The OCR engine was off so that only the PDF/A step differs.

## Settings

All settings are environment variables, so they work from the command line, the Python API (`ocrmypdf.ocr`) and wrappers such as Paperless-ngx:

| Variable | Default | Meaning |
|---|---|---|
| `ASPIC_BINARY` | `aspic` on `PATH` | Path to the Aspic executable |
| `ASPIC_ARGS` | none | Extra `aspic convert` arguments, e.g. `--font-dir /srv/fonts` |
| `ASPIC_FALLBACK` | none | `ghostscript` hands a file to Ghostscript when Aspic cannot convert it; otherwise OCRmyPDF stops with Aspic's message |

`--output-type pdfa-1`, `pdfa-2` and `pdfa-3` map to PDF/A-1b, 2b and 3b. OCRmyPDF still checks that Ghostscript is installed, since it uses it for other steps.

## Licences

The plugin is MIT. Aspic itself is AGPL-3.0, called as a separate program. A [commercial licence](https://aspic.dev/#pricing) covers closed-source products and hosted services that ship or run Aspic without the AGPL's obligations.

Made by ALGD LTD. Issues: https://github.com/Huckcity/aspic/issues
