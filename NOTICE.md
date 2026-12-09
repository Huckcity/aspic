# Third-party material in Aspic

| What | Where | Licence |
|---|---|---|
| Liberation Sans, Serif and Mono fonts (Red Hat) | `fonts/Liberation*.ttf` | SIL Open Font License 1.1 (`fonts/LICENSE-Liberation.txt`) |
| Noto Sans Math, Noto Sans Symbols 2 (Google) | `fonts/Noto*.ttf` | see `fonts/LICENSE-Noto.txt` |
| Adobe Glyph List and ZapfDingbats list | compiled into `src/fonts/data.rs` | BSD-3-Clause (`tools/data/LICENSE-AGL`) |
| Standard encodings and CFF standard strings, from pdf.js | compiled into `src/fonts/data.rs` | Apache-2.0 |
| mimalloc (Microsoft), linked into the static Linux (musl) `aspic` binary as its memory allocator | `mimalloc` crate | MIT |
| Standard 14 font widths, from the URW base35 AFM files | compiled into `src/fonts/data.rs` | font metrics (facts); the URW fonts themselves are not included |

The bundled fonts are embedded into converted PDFs only when a document uses a font it never embedded. Both font licences allow embedding in documents.

The ICC profiles Aspic writes (sRGB, gray and CMYK) are generated in code and carry no third-party licence.
