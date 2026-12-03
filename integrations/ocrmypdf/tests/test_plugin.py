# SPDX-License-Identifier: MIT
"""Unit tests with a stand-in aspic executable; tests/test_e2e.py runs the real one."""

import json
import os
import stat
import sys
from pathlib import Path
from types import SimpleNamespace

import pikepdf
import pytest
from ocrmypdf.exceptions import MissingDependencyError, SubprocessOutputError

import ocrmypdf_aspic as plugin

FAKE = """#!{python}
import json, sys
args = sys.argv[1:]
if args == ["--version"]:
    print("aspic {version}")
    sys.exit(0)
open({log!r}, "a").write(json.dumps(args) + "\\n")
if {fail}:
    sys.stderr.write("could not parse xref\\n")
    sys.exit(1)
out = args[args.index("-o") + 1]
rep = args[args.index("--report-json") + 1]
open(out, "wb").write(open(args[1], "rb").read())
json.dump({{"fixes": {{"embedded fonts": 3, "added output intent": 1}}}}, open(rep, "w"))
"""


def fake_aspic(tmp_path, monkeypatch, version="0.1.0", fail=False):
    log = tmp_path / "calls.jsonl"
    exe = tmp_path / "aspic"
    exe.write_text(FAKE.format(python=sys.executable, version=version, log=str(log), fail=fail))
    exe.chmod(exe.stat().st_mode | stat.S_IEXEC)
    monkeypatch.setenv("ASPIC_BINARY", str(exe))
    return log


def blank_pdf(path: Path, pages: int = 1) -> Path:
    with pikepdf.new() as pdf:
        for _ in range(pages):
            pdf.add_blank_page()
        pdf.save(path)
    return path


def run_hook(tmp_path, pages):
    out = tmp_path / "out.pdf"
    return plugin.generate_pdfa(
        pdf_pages=pages,
        pdfmark=tmp_path / "pdfmark.ps",
        output_file=out,
        context=None,
        pdf_version="1.7",
        pdfa_part="2",
        progressbar_class=None,
        stop_on_soft_error=False,
    ), out


@pytest.mark.parametrize("given,want", [("1", "1"), ("2", "2"), ("3", "3"), ("2b", "2"), (2, "2")])
def test_part_number(given, want):
    assert plugin.part_number(given) == want


def test_part_number_rejects_part_4():
    with pytest.raises(SubprocessOutputError):
        plugin.part_number("4")


def test_build_command_appends_extra_args(monkeypatch):
    monkeypatch.setenv("ASPIC_ARGS", "--font-dir '/opt/my fonts'")
    cmd = plugin.build_command("aspic", Path("a.pdf"), Path("b.pdf"), "2", Path("r.json"))
    assert cmd == ["aspic", "convert", "a.pdf", "-o", "b.pdf", "--part", "2",
                   "--report-json", "r.json", "--font-dir", "/opt/my fonts"]


def test_generate_pdfa_runs_aspic(tmp_path, monkeypatch):
    log = fake_aspic(tmp_path, monkeypatch)
    result, out = run_hook(tmp_path, [blank_pdf(tmp_path / "in.pdf")])
    assert result == out and out.stat().st_size > 0
    args = json.loads(log.read_text().splitlines()[0])
    assert args[0] == "convert" and args[args.index("--part") + 1] == "2"


def test_generate_pdfa_merges_several_inputs(tmp_path, monkeypatch):
    fake_aspic(tmp_path, monkeypatch)
    pages = [blank_pdf(tmp_path / "a.pdf", 2), blank_pdf(tmp_path / "b.pdf", 3)]
    _, out = run_hook(tmp_path, pages)
    with pikepdf.open(out) as pdf:
        assert len(pdf.pages) == 5


def test_failure_raises_with_aspics_message(tmp_path, monkeypatch):
    fake_aspic(tmp_path, monkeypatch, fail=True)
    monkeypatch.delenv("ASPIC_FALLBACK", raising=False)
    with pytest.raises(SubprocessOutputError, match="could not parse xref"):
        run_hook(tmp_path, [blank_pdf(tmp_path / "in.pdf")])


def test_failure_can_fall_back_to_ghostscript(tmp_path, monkeypatch):
    fake_aspic(tmp_path, monkeypatch, fail=True)
    monkeypatch.setenv("ASPIC_FALLBACK", "ghostscript")
    result, _ = run_hook(tmp_path, [blank_pdf(tmp_path / "in.pdf")])
    assert result is None  # pluggy then calls OCRmyPDF's Ghostscript hook


def test_check_options_needs_aspic(tmp_path, monkeypatch):
    monkeypatch.setenv("ASPIC_BINARY", str(tmp_path / "missing"))
    with pytest.raises(MissingDependencyError, match="ASPIC_BINARY"):
        plugin.check_options(SimpleNamespace(output_type="pdfa-2"))


def test_check_options_ignores_plain_pdf_output(tmp_path, monkeypatch):
    monkeypatch.setenv("ASPIC_BINARY", str(tmp_path / "missing"))
    plugin.check_options(SimpleNamespace(output_type="pdf"))


def test_check_options_rejects_old_aspic(tmp_path, monkeypatch):
    fake_aspic(tmp_path, monkeypatch, version="0.0.9")
    with pytest.raises(MissingDependencyError, match="0.1.0 or later"):
        plugin.check_options(SimpleNamespace(output_type="pdfa-2"))
