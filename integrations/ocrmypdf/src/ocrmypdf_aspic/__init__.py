# SPDX-License-Identifier: MIT
"""OCRmyPDF plugin: make the PDF/A with Aspic instead of Ghostscript.

OCRmyPDF calls its ``generate_pdfa`` hook whenever it needs a real PDF/A
conversion (``--pdfa-backend ghostscript``, or ``auto`` when its own pikepdf
pass cannot approve the file). This plugin answers that hook by running the
``aspic`` command line, so the Ghostscript step is replaced and everything else
in OCRmyPDF (OCR, metadata, optimisation) stays as it is.

Settings come from the environment, so they work the same from the command
line, the Python API and wrappers such as Paperless-ngx:

``ASPIC_BINARY``
    Path to the ``aspic`` executable (default: ``aspic`` on ``PATH``).
``ASPIC_ARGS``
    Extra arguments for ``aspic convert``, split like a shell would, for
    example ``--font-dir /usr/share/fonts/custom``.
``ASPIC_FALLBACK``
    Set to ``ghostscript`` to hand a file to Ghostscript when Aspic cannot
    convert it. By default a failure stops OCRmyPDF with Aspic's message.
"""

from __future__ import annotations

import json
import logging
import os
import re
import shlex
import shutil
import subprocess
import tempfile
from pathlib import Path

from ocrmypdf import hookimpl
from ocrmypdf.exceptions import MissingDependencyError, SubprocessOutputError

__version__ = "0.1.0"

log = logging.getLogger(__name__)

MIN_ASPIC = (0, 1, 0)


def aspic_binary() -> str:
    return os.environ.get("ASPIC_BINARY") or "aspic"


def aspic_version(binary: str) -> tuple[int, ...] | None:
    """Return Aspic's version, or None if it cannot be run."""
    exe = shutil.which(binary)
    if exe is None:
        return None
    try:
        out = subprocess.run(
            [exe, "--version"], capture_output=True, text=True, timeout=30, check=False
        )
    except OSError:
        return None
    m = re.search(r"(\d+)\.(\d+)\.(\d+)", out.stdout + out.stderr)
    return tuple(int(x) for x in m.groups()) if m else None


def part_number(pdfa_part: str) -> str:
    """OCRmyPDF passes '1', '2', '3' or a flavour such as '2b'."""
    m = re.match(r"\s*([123])", str(pdfa_part))
    if not m:
        raise SubprocessOutputError(f"Aspic cannot produce PDF/A part {pdfa_part!r}")
    return m.group(1)


def build_command(binary: str, src: Path, dst: Path, part: str, report: Path) -> list[str]:
    cmd = [binary, "convert", str(src), "-o", str(dst), "--part", part]
    cmd += ["--report-json", str(report)]
    cmd += shlex.split(os.environ.get("ASPIC_ARGS", ""))
    return cmd


def merge_pages(pdf_pages: list[Path], workdir: Path) -> Path:
    """Ghostscript's hook receives a list of PDFs to concatenate; Aspic takes one."""
    if len(pdf_pages) == 1:
        return Path(pdf_pages[0])
    import pikepdf

    merged = workdir / "aspic_input.pdf"
    with pikepdf.new() as out:
        for page_file in pdf_pages:
            with pikepdf.open(page_file) as src:
                out.pages.extend(src.pages)
        out.save(merged)
    return merged


def summarise(report: Path) -> str:
    try:
        fixes = json.loads(report.read_text()).get("fixes", {})
    except (OSError, ValueError):
        return ""
    top = sorted(fixes.items(), key=lambda kv: -kv[1])[:5]
    return "; ".join(f"{n} x {name}" for name, n in top)


@hookimpl
def check_options(options):
    if not (options.output_type == "auto" or options.output_type.startswith("pdfa")):
        return
    binary = aspic_binary()
    version = aspic_version(binary)
    if version is None:
        raise MissingDependencyError(
            f"ocrmypdf-aspic: could not run {binary!r}. Install Aspic "
            "(https://aspic.dev, `cargo install aspic` or a release binary) or "
            "set ASPIC_BINARY to its path."
        )
    if version < MIN_ASPIC:
        raise MissingDependencyError(
            "ocrmypdf-aspic needs Aspic "
            f"{'.'.join(map(str, MIN_ASPIC))} or later (found {'.'.join(map(str, version))})"
        )


@hookimpl
def generate_pdfa(
    pdf_pages,
    pdfmark,
    output_file,
    context,
    pdf_version,
    pdfa_part,
    progressbar_class,
    stop_on_soft_error,
):
    binary = aspic_binary()
    part = part_number(pdfa_part)
    output_file = Path(output_file)
    with tempfile.TemporaryDirectory(prefix="ocrmypdf-aspic-") as tmp:
        workdir = Path(tmp)
        src = merge_pages([Path(p) for p in pdf_pages], workdir)
        report = workdir / "report.json"
        cmd = build_command(binary, src, output_file, part, report)
        log.debug("Running %s", shlex.join(cmd))
        proc = subprocess.run(cmd, capture_output=True, text=True, check=False)
        ok = proc.returncode == 0 and output_file.exists() and output_file.stat().st_size > 0
        if not ok:
            detail = (proc.stderr or proc.stdout).strip()[-800:]
            if os.environ.get("ASPIC_FALLBACK", "").lower() == "ghostscript":
                log.warning("Aspic could not convert this file (%s); using Ghostscript", detail)
                return None
            raise SubprocessOutputError(f"Aspic could not make a PDF/A-{part}b: {detail}")
        fixes = summarise(report)
    log.info("PDF/A-%sb made by Aspic%s", part, f" ({fixes})" if fixes else "")
    return output_file
