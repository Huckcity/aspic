#!/usr/bin/env python3
"""veraPDF a few files and print failed rules with a sample check each.
python3 bench/vcheck.py [--flavour 2b] [--n 3] file.pdf ..."""
import json, os, subprocess, sys
HERE = os.path.dirname(os.path.abspath(__file__))
args = sys.argv[1:]
flavour, n = "2b", 2
if "--flavour" in args:
    i = args.index("--flavour"); flavour = args[i + 1]; del args[i:i + 2]
if "--n" in args:
    i = args.index("--n"); n = int(args[i + 1]); del args[i:i + 2]
out = subprocess.run(["java", "-cp", os.path.join(HERE, "tools/vera/lib/*"), "org.verapdf.apps.GreenfieldCliWrapper",
                      "-f", flavour, "--format", "json", "--maxfailuresdisplayed", str(n)] + args,
                     capture_output=True, text=True).stdout
for job in json.loads(out)["report"]["jobs"]:
    name = os.path.basename(job["itemDetails"]["name"])
    vr = job.get("validationResult")
    if not vr:
        print(name, "EXCEPTION", str(job.get("taskException"))[:300]); continue
    vr = vr[0]
    print(name, "PASS" if vr["compliant"] else "FAIL")
    for r in vr["details"]["ruleSummaries"]:
        print(f'  {r["clause"]}-{r["testNumber"]} x{r["failedChecks"]}')
        for c in r["checks"][:n]:
            print("     ", c["context"][-110:], "|", c.get("errorMessage", "")[:170])
