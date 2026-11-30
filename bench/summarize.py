#!/usr/bin/env python3
"""Markdown tables from bench/out/final-*/results.json."""
import json, os, glob, collections
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")
NAMES = {"govdocs": "GovDocs1 (1,039)", "pdfjs": "pdf.js tests (1,108)"}

def load(tool, fl, c):
    p = os.path.join(OUT, f"final-{tool}-{fl}-{c}", "results.json")
    return json.load(open(p))["results"] if os.path.exists(p) else None

def pct(a, b):
    return f"{100*a/b:.1f}%" if b else "-"

def main():
    rows = ["| Converter | Corpus | Converted | Passes veraPDF | Passes and unchanged | Median s/file |", "|---|---|---|---|---|---|"]
    for c in ["govdocs", "pdfjs"]:
        for tool, label in [("aspic", "**Aspic**"), ("gs", "Ghostscript 10.07")]:
            r = load(tool, "2b", c)
            if not r:
                continue
            n = len(r)
            conv = sum(1 for v in r.values() if v.get("exists"))
            comp = sum(1 for v in r.values() if v.get("compliant"))
            unch = sum(1 for v in r.values() if v.get("compliant") and (v.get("visual") or {}).get("diff") is not None and v["visual"]["diff"] < 0.5)
            secs = sorted(v.get("secs", 0) for v in r.values() if v.get("secs") is not None)
            rows.append(f"| {label} | {NAMES[c]} | {conv} | {comp} ({pct(comp, n)}) | {unch} ({pct(unch, n)}) | {secs[len(secs)//2]:.2f} |")
    print("\n".join(rows))
    print("\n**Other PDF/A levels (Aspic, veraPDF with the matching profile):**\n")
    print("| Level | GovDocs1 | pdf.js tests |\n|---|---|---|")
    for fl in ["1b", "2b", "2u", "3b"]:
        cells = []
        for c in ["govdocs", "pdfjs"]:
            r = load("aspic", fl, c)
            if r:
                comp = sum(1 for v in r.values() if v.get("compliant"))
                cells.append(f"{comp}/{len(r)} ({pct(comp, len(r))})")
            else:
                cells.append("-")
        print(f"| PDF/A-{fl} | {cells[0]} | {cells[1]} |")
    for c in ["govdocs", "pdfjs"]:
        r = load("aspic", "2b", c)
        if not r:
            continue
        emb = [v for v in r.values() if v.get("visual") and v["visual"].get("diff") is not None and not v.get("substituted")]
        ok = sum(1 for v in emb if v["visual"]["diff"] < 0.5)
        sub = sum(1 for v in r.values() if v.get("substituted"))
        print(f"\n{NAMES[c]}: files whose fonts were all embedded: {len(emb)}, unchanged {ok} ({pct(ok, len(emb))}); files that needed substitute fonts: {sub}")
        cnt = collections.Counter(k for v in r.values() if not v.get("compliant") for k in v.get("rules", {}))
        print("failing rules: " + ", ".join(f"{k} ({n})" for k, n in cnt.most_common(12)))
        fails = [k for k, v in r.items() if not v.get("exists")]
        print(f"not converted ({len(fails)}): " + ", ".join(f"{k}: {r[k].get('err','')[:70]}" for k in fails))

main()
