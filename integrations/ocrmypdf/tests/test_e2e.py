# SPDX-License-Identifier: MIT
"""Run OCRmyPDF itself with the plugin and a real aspic binary (skipped if absent)."""

import shutil
import subprocess
import sys

import pikepdf
import pytest

import ocrmypdf_aspic as plugin

pytestmark = pytest.mark.skipif(
    plugin.aspic_version(plugin.aspic_binary()) is None or shutil.which("gs") is None,
    reason="needs the aspic binary and Ghostscript on PATH",
)


def text_pdf_with_unembedded_font(path):
    """One page of Helvetica text with no font program: not valid PDF/A as it stands."""
    with pikepdf.new() as pdf:
        page = pdf.add_blank_page(page_size=(612, 792))
        font = pdf.make_indirect(pikepdf.Dictionary(
            Type=pikepdf.Name.Font, Subtype=pikepdf.Name.Type1, BaseFont=pikepdf.Name.Helvetica,
            Encoding=pikepdf.Name.WinAnsiEncoding,
        ))
        page.Resources = pikepdf.Dictionary(Font=pikepdf.Dictionary(F1=font))
        page.Contents = pdf.make_stream(b"BT /F1 24 Tf 72 700 Td (Archive me) Tj ET")
        pdf.save(path)


def test_ocrmypdf_makes_pdfa_with_aspic(tmp_path):
    src, out = tmp_path / "in.pdf", tmp_path / "out.pdf"
    text_pdf_with_unembedded_font(src)
    proc = subprocess.run(
        [sys.executable, "-m", "ocrmypdf", "-v1", "--skip-text", "--ocr-engine", "none",
         "--output-type", "pdfa-2", "--pdfa-backend", "ghostscript", str(src), str(out)],
        capture_output=True, text=True, check=False,
    )
    assert proc.returncode == 0, proc.stderr
    assert "made by Aspic" in proc.stderr
    with pikepdf.open(out) as pdf:
        meta = pdf.open_metadata()
        assert meta.pdfa_status == "2B"
        font = pdf.pages[0].Resources.Font.F1
        descriptor = font.get("/FontDescriptor") or font.DescendantFonts[0].FontDescriptor
        assert any(k in descriptor for k in ("/FontFile", "/FontFile2", "/FontFile3"))
