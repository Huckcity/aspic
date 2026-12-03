#!/bin/sh
# A/B: OCRmyPDF with and without ocrmypdf-aspic on one folder of PDFs, then judge both with
# Aspic's bench/judge.py (veraPDF 1.28 + first-three-pages visual diff).
#
#   integrations/ocrmypdf/bench/run.sh <corpus-dir> <work-dir> [auto|ghostscript]
#
# Needs two virtualenvs, $PLAIN (ocrmypdf only) and $PLUGIN (ocrmypdf + this package),
# the aspic binary on PATH, Ghostscript, and bench/tools/vera (see docs/STATUS.md).
set -eu

if [ "${1:-}" = __one ]; then   # internal: __one <plain|plugin> <file>
  kind=$2; f=$3; b=$(basename "$f" .pdf)
  if [ "$kind" = plugin ]; then venv=$PLUGIN; else venv=$PLAIN; fi
  start=$(date +%s.%N); rc=0
  timeout 300 "$venv/bin/ocrmypdf" -j 1 --skip-text --ocr-engine none --output-type pdfa-2 \
    --pdfa-backend "$BACKEND" "$f" "$WORK/$kind/$b.pdf" > "$WORK/log/$kind-$b.log" 2>&1 || rc=$?
  echo "$kind,$b,$rc,$(echo "$(date +%s.%N) - $start" | bc)"
  exit 0
fi

corpus=$1; WORK=$2; BACKEND=${3:-auto}
: "${PLAIN:?set PLAIN to a venv with ocrmypdf}" "${PLUGIN:?set PLUGIN to a venv with ocrmypdf-aspic}"
export WORK BACKEND PLAIN PLUGIN
self=$(cd "$(dirname "$0")" && pwd)/$(basename "$0")
root=$(cd "$(dirname "$0")/../../.." && pwd)
mkdir -p "$WORK/plain" "$WORK/plugin" "$WORK/log"

for kind in plain plugin; do
  for f in "$corpus"/*.pdf; do printf '%s\n%s\n' "$kind" "$f"; done
done | xargs -P "$(nproc)" -n 2 "$self" __one > "$WORK/runs.csv"

for kind in plain plugin; do
  uv run -q --with numpy "$root/bench/judge.py" --corpus "$corpus" --out "$WORK/judge-$kind" \
    --cmd "cp $WORK/$kind/\$(basename {in}) {out}" > "$WORK/judge-$kind.md"
  echo "== $kind"; head -6 "$WORK/judge-$kind.md"
done
