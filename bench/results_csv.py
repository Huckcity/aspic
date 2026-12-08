#!/usr/bin/env python3
"""Flatten judge.py runs (results.json) into one per-file CSV.

    python3 bench/results_csv.py RUN_DIR [RUN_DIR ...] > results.csv

reverted_to_plain_pdf is 1 when the converter's stderr says Ghostscript gave up on PDF/A
("reverting to normal PDF output"). judge.py keeps only the last 400 characters of stderr.
"""
import csv, json, os, sys

w = csv.writer(sys.stdout, lineterminator="\n")
w.writerow(["run", "file", "exit_code", "compliant", "failed_rules", "visual_diff_pct", "substituted_fonts", "reverted_to_plain_pdf"])
for run in sys.argv[1:]:
    res = json.load(open(os.path.join(run, "results.json")))["results"]
    name = os.path.basename(os.path.normpath(run))
    for f in sorted(res):
        r = res[f]
        err = " ".join(r.get("err", "").split())
        diff = (r.get("visual") or {}).get("diff")
        w.writerow([name, f, r.get("rc"), int(bool(r.get("compliant"))), ";".join(sorted(r.get("rules", {}))),
                    "" if diff is None else diff, r.get("substituted", ""),
                    int("reverting to normal PDF output" in err)])
