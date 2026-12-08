#!/bin/sh
# Aspic vs Ghostscript on GovDocs1 zip 001 (284 PDFs), with every Ghostscript flag spelled out.
# This is the run behind the "Rerun it on your own machine" table on aspic.dev/vs-ghostscript-pdfa/.
#
#   bench/ghostscript-zip001.sh <work-dir>
#
# Needs: the aspic binary ($ASPIC, default `aspic`), Ghostscript ($GS, default `gs`; 10.07.1 was used),
# poppler's pdftoppm, uv, Java, and veraPDF 1.28 jars in bench/tools/vera/lib (docs/STATUS.md; the
# greenfield-apps-1.28.1.jar from the docker.io/verapdf/cli:v1.28.1 image also works on its own).
# Ghostscript's own PDFA_def.ps is used with the sRGB profile path filled in and its placeholder
# "/Title (Title)" pdfmark removed. Set GS_LIB_DIR / GS_ICC_DIR if your distribution keeps them elsewhere
# (Debian: /usr/share/ghostscript/<version>/lib and .../iccprofiles).
set -eu
work=$1
root=$(cd "$(dirname "$0")/.." && pwd)
ASPIC=${ASPIC:-aspic}; GS=${GS:-gs}
GS_LIB_DIR=${GS_LIB_DIR:-/usr/share/ghostscript/lib}; GS_ICC_DIR=${GS_ICC_DIR:-/usr/share/ghostscript/iccprofiles}
mkdir -p "$work" && cd "$work"
[ -f 001.zip ] || curl -sS -O https://digitalcorpora.s3.amazonaws.com/corpora/files/govdocs1/zipfiles/001.zip
[ -d in ] || unzip -q -j 001.zip '*.pdf' -d in
sed -e '/\/Title (Title)/d' -e '/\/DOCINFO pdfmark/d' -e "s#(srgb.icc)#($GS_ICC_DIR/srgb.icc)#" \
  "$GS_LIB_DIR/PDFA_def.ps" > PDFA_def.ps
cat > gs-pdfa.sh <<GSEOF
#!/bin/sh
exec "$GS" -q -dPDFA=2 -dBATCH -dNOPAUSE -dNOOUTERSAVE -sColorConversionStrategy=RGB -sDEVICE=pdfwrite \\
  -dPDFACompatibilityPolicy=\${POLICY:-0} --permit-file-read=$GS_ICC_DIR/ \\
  -sOutputFile="\$2" "$PWD/PDFA_def.ps" "\$1"
GSEOF
chmod +x gs-pdfa.sh
J="uv run -q --with numpy python -I $root/bench/judge.py --jobs 6 --timeout 180 --corpus $PWD/in"
$J --out aspic-2b --cmd "$ASPIC convert {in} -o {out} --report-json {report}" > aspic-2b.md
POLICY=0 $J --out gs0-2b --cmd "$PWD/gs-pdfa.sh {in} {out}" > gs0-2b.md
POLICY=1 $J --out gs1-2b --cmd "$PWD/gs-pdfa.sh {in} {out}" > gs1-2b.md
python3 -I "$root/bench/results_csv.py" aspic-2b gs0-2b gs1-2b > results-govdocs001-rerun.csv
for r in aspic-2b gs0-2b gs1-2b; do echo "== $r"; sed -n 4,6p $r.md; done
