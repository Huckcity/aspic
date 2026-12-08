# Aspic

**Convert any PDF to valid PDF/A (1b, 2b, 2u, 3b), checked by veraPDF.** One Rust engine: a command line for Linux, macOS and Windows, a library, and a WebAssembly build that runs the converter in the browser at [aspic.dev](https://aspic.dev).

Aspic rewrites a PDF so it meets ISO 19005. It embeds fonts that were never embedded, rebuilds TrueType, Type 1 and CFF programs so every glyph and width agrees with the font dictionary, adds output intents and device-independent colour, writes XMP metadata, removes what the standard forbids (JavaScript, launch actions, transfer functions, encryption) and draws appearances for annotations that had none. Pages keep looking the way they did.

## Results

Every converted file was judged by [veraPDF](https://verapdf.org) 1.28, the PDF Association's reference validator. "Unchanged" means the first three pages render the same before and after (poppler at 40 dpi, RGB, under 0.5% of pixels differing by more than 40 levels). Ghostscript ran its documented PDF/A-2 recipe (`-dPDFA=2 -sColorConversionStrategy=RGB` with `PDFA_def.ps`) on the same files and was judged the same way.

| Converter | Corpus | Converted | Passes veraPDF | Passes and unchanged | Median s/file |
|---|---|---|---|---|---|
| **Aspic** | GovDocs1 (1,039) | 1039 | 1034 (99.5%) | 791 (76.1%) | 0.07 |
| Ghostscript 10.07 | GovDocs1 (1,039) | 1039 | 932 (89.7%) | 557 (53.6%) | 0.26 |
| **Aspic** | pdf.js tests (1,108) | 1099 | 1035 (93.4%) | 920 (83.0%) | 0.01 |
| Ghostscript 10.07 | pdf.js tests (1,108) | 1107 | 996 (89.9%) | 739 (66.7%) | 0.08 |

**Other PDF/A levels (Aspic, veraPDF with the matching profile):**

| Level | GovDocs1 | pdf.js tests |
|---|---|---|
| PDF/A-1b | 1033/1039 (99.4%) | 1042/1108 (94.0%) |
| PDF/A-2b | 1034/1039 (99.5%) | 1035/1108 (93.4%) |
| PDF/A-2u | 1034/1039 (99.5%) | 1033/1108 (93.2%) |
| PDF/A-3b | 1033/1039 (99.4%) | 1031/1108 (93.1%) |


- **GovDocs1** ([digitalcorpora.org](https://digitalcorpora.org/corpora/file-corpora/files/)): every PDF in zip files 001 to 004, real US government documents from the 1990s and 2000s. Most never embedded their fonts.
- **pdf.js test suite** ([mozilla/pdf.js](https://github.com/mozilla/pdf.js/tree/master/test/pdfs)): every PDF in the repository, collected because each one broke a PDF reader once: damaged cross-references, fuzzed files, odd fonts, encryption, forms.

**Fidelity.** Of the GovDocs1 files whose fonts were already embedded, all 290 render unchanged; on the pdf.js suite 686 of 706 do (the rest mostly lose transfer functions, which PDF/A forbids, or render differently because the original confused the reference renderer). 749 GovDocs1 files had fonts that were never embedded. No file holds those shapes: the reference renderer improvises its own substitute, and Aspic embeds the same font from the system when it can or a substitute with the document's widths, so those pages can differ in glyph shapes while every line breaks in the same place.

### What is not clean, and why

- **GovDocs1, 5 files:** one Symbol font that veraPDF itself misreads (its original fails the same way); one forbidden action, one DeviceN colorant missing from a Colorants dictionary, one DeviceCMYK case and one .notdef reference that Aspic doesn't yet repair.
- **pdf.js suite:** 9 files can't be converted: 6 need a password the test suite supplies separately (`--password` converts them), 3 aren't recoverable PDFs. The remaining failures are mostly CJK fonts that were never embedded and have no ToUnicode map (no substitute can be chosen without knowing the characters), DeviceN colour spaces without Colorants dictionaries (needs evaluating tint transforms), JPEG 2000 images with unusual channel layouts, and non-embedded predefined CMaps outside the PDF 1.7 set.
- **Not produced:** the accessible "a" levels (they need a tagged structure tree), OCR, and PDF/A-4. PDF/A-1 can't hold JPEG 2000 images or transparency: soft masks and blend modes are dropped there, which changes the look of such pages.
- **Visual changes by design:** transfer functions and halftones are removed (forbidden), interpolation flags cleared, invisible or hidden annotations dropped.

## Use

```sh
aspic convert in.pdf -o out.pdf                       # PDF/A-2b
aspic convert in.pdf -o out.pdf --level u             # PDF/A-2u: text is searchable and copyable
aspic convert in.pdf -o out.pdf --part 1              # PDF/A-1b for older systems
aspic convert ./inbox -o ./archive                    # a folder, in parallel, keeping its structure
aspic convert invoice.pdf --facturx invoice.xml -o e-invoice.pdf   # Factur-X / ZUGFeRD / XRechnung, PDF/A-3b
aspic convert report.pdf --attach data.csv:Source -o report.pdf   # any attachment, with its AFRelationship
aspic convert locked.pdf --password secret -o out.pdf
aspic convert in.pdf -o out.pdf --report              # list every fix
```

Fonts that were never embedded are looked up on the machine first (`--font-dir` adds directories, `--no-system-fonts` turns the lookup off), then replaced with a bundled substitute: Liberation Sans, Serif or Mono for text, Noto Sans Math and Symbols 2 for symbol fonts. The substitute's advance widths are rewritten to the document's own widths, so lines break exactly where they did.

### OCRmyPDF

[`ocrmypdf-aspic`](integrations/ocrmypdf) is an OCRmyPDF plugin (MIT) that makes OCRmyPDF's PDF/A with Aspic instead of Ghostscript: installed next to OCRmyPDF, with the `aspic` binary on `PATH`. On the 284 PDFs of GovDocs1 zip 001, OCRmyPDF's output passed veraPDF for 284 files with the plugin and 201 without it ([results](integrations/ocrmypdf/README.md#results)).

### Library

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let input = std::fs::read("in.pdf")?;
    let opts = aspic::Options { part: 2, conformance: 'U', ..Default::default() };
    let (pdf, report) = aspic::convert(&input, &opts).map_err(|e| e.to_string())?;
    std::fs::write("out.pdf", pdf)?;
    for (fix, count) in &report.fixes { println!("{count} × {fix}"); }
    Ok(())
}
```

### WebAssembly

`site/build.sh` builds the engine for `wasm32-unknown-unknown` and the browser app in `site/public`. The converter runs in a Web Worker; nothing is uploaded.

## How it works

1. **Load** with a tolerant parser: xref tables and streams, object streams, incremental updates, and a full rebuild by scanning when the cross-reference is damaged or objects are missing. Standard security handler revisions 2 to 6 (RC4, AES-128, AES-256) with the empty or a given password.
2. **Clean the structure**: catalog, pages, actions, annotations and forms, optional content, ExtGStates, images (JPEG 2000 codestreams are wrapped in proper JP2 headers), LZW and Brotli streams re-encoded as Flate, external streams removed, page trees flattened with inherited attributes made explicit.
3. **Walk every content stream** with its resources (pages, forms, patterns, Type 3 glyphs, appearances), rewrite it in unambiguous syntax, record which character codes each font shows.
4. **Repair fonts**. TrueType programs are rebuilt with one composite glyph per code pointing at the original outline, carrying the width the PDF asks for, behind a single symbolic cmap, so every reader resolves the same glyph and width. Type 1 and CFF programs get their charstring widths patched (subroutines are flattened when a width hides inside one), missing glyphs added, fractional nominal widths normalised and encoding supplements made explicit. Codes that could only show `.notdef` (CID 0) are removed and their advance is put back as a TJ adjustment, so nothing else moves. Level U completes ToUnicode maps from glyph names and the original cmaps.
5. **Colour**: an sRGB output intent (or the document's own valid one) plus Default colour spaces for the other device spaces. The CMYK profile is generated in code from the same corner model viewers use for DeviceCMYK, so colours stay where they were. Broken ICC profiles are replaced; same-named Separations are unified.
6. **Metadata**: Info and XMP rebuilt to agree exactly, with `pdfaid` and (for e-invoices) the Factur-X extension schema.
7. **Write** a fresh file: renumbered objects, a classic cross-reference table, nothing unreachable.

## Build and test

```sh
cargo build --release
cargo test --release            # unit tests and synthetic end-to-end conversions; no corpus needed
```

The benchmark needs Java, poppler (`pdftoppm`) and `uv`; `bench/judge.py --help` explains the rig, `bench/final.sh` reruns everything above. veraPDF is fetched with Maven into `bench/tools/vera` (see `docs/STATUS.md`).

## Licence

Aspic is free software under the [GNU AGPL v3](LICENSE). To use it in a closed-source product or hosted service without the AGPL's obligations, buy a [commercial licence](COMMERCIAL.md). Bundled fonts and data tables keep their own licences ([NOTICE.md](NOTICE.md)).

Made by ALGD LTD.
