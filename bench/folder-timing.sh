#!/bin/sh
# Folder-mode throughput of two aspic binaries, interleaved so both see the same machine load.
#
#   bench/folder-timing.sh <old-aspic> <new-aspic> <corpus-dir> <rounds> <jobs...>
#   e.g. bench/folder-timing.sh ./aspic-0.1.0 ./aspic-0.1.1 bench/corpus/govdocs/001 2 16 6 1
#
# Prints CSV: round,binary,jobs,wall_s,user_s,sys_s,files_written,loadavg. Needs GNU time
# (/usr/bin/time). Outputs are kept in $TMPDIR/aspic-timing for comparison and veraPDF.
set -u
OLD=$1; NEW=$2; IN=$3; rounds=$4; shift 4
work=${TMPDIR:-/tmp}/aspic-timing
mkdir -p "$work"
echo "round,binary,jobs,wall_s,user_s,sys_s,files,loadavg"
for r in $(seq 1 "$rounds"); do
  for j in "$@"; do
    for b in old new; do
      if [ "$b" = old ]; then bin=$OLD; else bin=$NEW; fi
      out=$(mktemp -d "$work/out-$b-j$j-XXXX"); chmod 755 "$out"
      tf=$(mktemp)
      /usr/bin/time -o "$tf" -f "%e,%U,%S" "$bin" convert "$IN" -o "$out" -q -j "$j" >/dev/null 2>&1
      echo "$r,$b,$j,$(tail -1 "$tf"),$(ls "$out" | wc -l),$(cut -d' ' -f1 /proc/loadavg)"
      rm -f "$tf"
    done
  done
done
