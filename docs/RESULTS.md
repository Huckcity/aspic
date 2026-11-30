# Final benchmark, 2026-11-30

Binary: commit 33ca77a, veraPDF 1.28 greenfield, Ghostscript 10.07.1, poppler 26.08.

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

GovDocs1 (1,039): files whose fonts were all embedded: 290, unchanged 290 (100.0%); files that needed substitute fonts: 749
failing rules: 6.2.11.5-1 (1), 6.5.1-1 (1), 6.2.11.8-1 (1), 6.2.4.3-3 (1), 6.2.4.4-1 (1)
not converted (0): 

pdf.js tests (1,108): files whose fonts were all embedded: 706, unchanged 686 (97.2%); files that needed substitute fonts: 391
failing rules: 6.2.11.8-1 (22), 6.2.11.5-1 (22), 6.2.11.4.1-2 (20), 6.2.11.4.1-1 (14), 6.2.4.4-1 (13), 6.2.11.3.1-1 (6), 6.2.8.3-1 (3), 6.2.11.2-1 (2), 6.2.11.3.3-1 (2), exception (2), 6.2.2-1 (2), 6.2.8.3-5 (2)
not converted (9): REDHAT-1531897-0.pdf: error: bench/corpus/pdfjs/REDHAT-1531897-0.pdf: no document catalog fo, bug1606566.pdf: error: bench/corpus/pdfjs/bug1606566.pdf: not a PDF file, issue21579.pdf: error: bench/corpus/pdfjs/issue21579.pdf: encrypted with a password or, issue6010_1.pdf: error: bench/corpus/pdfjs/issue6010_1.pdf: encrypted with a password o, issue6010_2.pdf: error: bench/corpus/pdfjs/issue6010_2.pdf: encrypted with a password o, issue9105_other.pdf: error: bench/corpus/pdfjs/issue9105_other.pdf: no document catalog fou, pr6531_1.pdf: error: bench/corpus/pdfjs/pr6531_1.pdf: encrypted with a password or u, print_protection.pdf: error: bench/corpus/pdfjs/print_protection.pdf: encrypted with a passw, saslprep-r6.pdf: error: bench/corpus/pdfjs/saslprep-r6.pdf: encrypted with a password o
