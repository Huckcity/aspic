#!/bin/sh
# Full benchmark with the current release binary. Writes bench/out/final-*/ and bench/out/final.md
cd "$(dirname "$0")/.."
J="uv run -q --with numpy bench/judge.py --jobs 12 --timeout 180"
A="$PWD/target/release/aspic convert {in} -o {out} --report-json {report}"
G="bench/tools/gs/gs-pdfa.sh {in} {out}"
: > bench/out/final.md
for c in govdocs pdfjs; do
  $J --corpus bench/corpus/$c --out bench/out/final-aspic-2b-$c --cmd "$A" >> bench/out/final.md 2>>bench/out/final.log
  $J --corpus bench/corpus/$c --out bench/out/final-gs-2b-$c --cmd "$G" >> bench/out/final.md 2>>bench/out/final.log
done
for f in "1b:--part 1" "2u:--level u" "3b:--part 3"; do
  fl=${f%%:*}; arg=${f#*:}
  for c in govdocs pdfjs; do
    $J --corpus bench/corpus/$c --out bench/out/final-aspic-$fl-$c --flavour $fl --no-visual --cmd "$A $arg" >> bench/out/final.md 2>>bench/out/final.log
  done
done
echo DONE >> bench/out/final.log
