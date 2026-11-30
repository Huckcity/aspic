#!/usr/bin/env python3
"""Judge Aspic (or any converter) on a corpus.

1. convert every PDF in --corpus with --cmd (template with {in} {out})
2. validate every output with veraPDF (the PDF Association's reference validator)
3. render first pages of input and output with pdftoppm and measure pixel change
4. print a markdown summary and write results.json

Run with: uv run --with numpy bench/judge.py --corpus bench/corpus/govdocs --out bench/out/run
"""
import argparse, json, os, shlex, subprocess, sys, time, glob, collections, hashlib
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
VERA = os.path.join(HERE, "tools", "vera", "lib", "*")


def convert(args, src, dst):
    rep = dst + ".report.json"
    cmd = args.cmd.format(**{"in": shlex.quote(src), "out": shlex.quote(dst), "report": shlex.quote(rep)})
    t = time.time()
    p = subprocess.Popen(cmd, shell=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, start_new_session=True)
    try:
        _, e = p.communicate(timeout=args.timeout)
        rc = p.returncode
        err = e.decode("utf-8", "replace")[-400:]
    except subprocess.TimeoutExpired:
        import signal
        os.killpg(p.pid, signal.SIGKILL)
        p.communicate()
        rc, err = -9, "timeout"
    r = {"rc": rc, "secs": round(time.time() - t, 3), "err": err.strip(), "exists": os.path.exists(dst) and os.path.getsize(dst) > 0}
    if os.path.exists(rep):
        try:
            j = json.load(open(rep))
            r["substituted"] = sum(v for k, v in j.get("fixes", {}).items() if "substitute" in k)
            r["dropped"] = j.get("fixes", {}).get("removed characters that would show .notdef", 0)
        except Exception:
            pass
        os.remove(rep)
    return r


def vera_shard(files, flavour, outjson):
    with open(outjson + ".lst", "w") as f:
        f.write("\n".join(files))
    cmd = ["java", "-Xmx2g", "-cp", VERA, "org.verapdf.apps.GreenfieldCliWrapper", "-f", flavour,
           "--format", "json", "--maxfailuresdisplayed", "1"] + files
    with open(outjson, "w") as f:
        subprocess.run(cmd, stdout=f, stderr=subprocess.DEVNULL, timeout=7200)


def parse_vera(path):
    res = {}
    try:
        raw = open(path).read()
        try:
            data = json.loads(raw)
        except Exception:
            # truncated output (the JVM died): keep the complete jobs
            cut = raw.rfind('}},{"itemDetails"')
            if cut < 0:
                return res
            data = json.loads(raw[:cut + 2] + "]}}")
    except Exception as e:
        return res
    for job in data.get("report", {}).get("jobs", []):
        name = os.path.basename(job.get("itemDetails", {}).get("name", ""))
        vr = job.get("validationResult")
        if isinstance(vr, list):
            vr = vr[0] if vr else None
        if not vr:
            res[name] = {"compliant": False, "rules": {"exception": 1}, "exception": str(job.get("taskException", ""))[:300]}
            continue
        rules = {}
        for r in vr.get("details", {}).get("ruleSummaries", []):
            key = f'{r["clause"]}-{r["testNumber"]}'
            rules[key] = r.get("failedChecks", 1)
            res.setdefault("_desc", {})[key] = r.get("description", "")[:160]
        res[name] = {"compliant": bool(vr.get("compliant")), "rules": rules}
    return res


def render(pdf, prefix, pages, dpi):
    subprocess.run(["pdftoppm", "-r", str(dpi), "-l", str(pages), pdf, prefix],
                   capture_output=True, timeout=300)
    return sorted(glob.glob(prefix + "*.ppm"))


def read_pgm(path):
    import numpy as np
    with open(path, "rb") as f:
        data = f.read()
    # P5\nW H\n255\n
    parts = data.split(maxsplit=4)
    w, h = int(parts[1]), int(parts[2])
    n = w * h * 3
    arr = np.frombuffer(parts[4][:n], dtype=np.uint8)
    if arr.size < n:
        arr = np.pad(arr, (0, n - arr.size))
    return arr.reshape(h, w, 3)


def visual(args, src, dst, tmp):
    import numpy as np
    a = render(src, os.path.join(tmp, "a"), args.pages, args.dpi)
    b = render(dst, os.path.join(tmp, "b"), args.pages, args.dpi)
    worst = 0.0
    if len(a) != len(b):
        return {"pages": len(a), "outpages": len(b), "diff": 100.0}
    for x, y in zip(a, b):
        A, B = read_pgm(x), read_pgm(y)
        if A.shape != B.shape:
            worst = max(worst, 100.0)
            continue
        d = np.abs(A.astype(np.int16) - B.astype(np.int16)).max(axis=2)
        frac = float((d > 40).mean()) * 100
        worst = max(worst, frac)
    for f in a + b:
        os.remove(f)
    return {"pages": len(a), "diff": round(worst, 3)}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--corpus", required=True, nargs="+")
    ap.add_argument("--out", required=True)
    ap.add_argument("--cmd", default=os.path.join(HERE, "..", "target", "release", "aspic") + " convert {in} -o {out} --report-json {report}")
    ap.add_argument("--flavour", default="2b")
    ap.add_argument("--limit", type=int, default=0)
    ap.add_argument("--jobs", type=int, default=14)
    ap.add_argument("--timeout", type=int, default=180)
    ap.add_argument("--pages", type=int, default=3)
    ap.add_argument("--dpi", type=int, default=40)
    ap.add_argument("--no-visual", action="store_true")
    ap.add_argument("--skip-convert", action="store_true")
    ap.add_argument("--files", help="file with list of basenames to restrict to")
    args = ap.parse_args()

    files = []
    for c in args.corpus:
        files += sorted(glob.glob(os.path.join(c, "*.pdf")))
    if args.files:
        keep = set(open(args.files).read().split())
        files = [f for f in files if os.path.basename(f) in keep]
    if args.limit:
        files = files[: args.limit]
    os.makedirs(args.out, exist_ok=True)
    pdfdir = os.path.join(args.out, "pdf")
    os.makedirs(pdfdir, exist_ok=True)
    results = {}
    t0 = time.time()

    def do_convert(src):
        name = os.path.basename(src)
        dst = os.path.join(pdfdir, name)
        if args.skip_convert:
            return name, {"rc": 0, "exists": os.path.exists(dst)}
        if os.path.exists(dst):
            os.remove(dst)
        return name, convert(args, src, dst)

    with ThreadPoolExecutor(args.jobs) as ex:
        for name, r in ex.map(do_convert, files):
            results[name] = {"src": next(f for f in files if os.path.basename(f) == name) if False else None, **r}
    src_of = {os.path.basename(f): f for f in files}
    print(f"converted {len(files)} files in {time.time()-t0:.0f}s", file=sys.stderr, flush=True)

    outs = [os.path.join(pdfdir, n) for n, r in results.items() if r["exists"]]
    nshard = max(1, min(12, len(outs) // 8 or 1))
    shards = [outs[i::nshard] for i in range(nshard)]
    t1 = time.time()
    with ThreadPoolExecutor(nshard) as ex:
        list(ex.map(lambda i: vera_shard(shards[i], args.flavour, os.path.join(args.out, f"vera{i}.json")), range(nshard)))
    vera = {}
    desc = {}
    for i in range(nshard):
        v = parse_vera(os.path.join(args.out, f"vera{i}.json"))
        desc.update(v.pop("_desc", {}))
        vera.update(v)
    # files whose shard died: validate again in small batches
    missing = [f for f in outs if os.path.basename(f) not in vera]
    if missing:
        batches = [missing[i:i + 4] for i in range(0, len(missing), 4)]
        def redo(i):
            vera_shard(batches[i], args.flavour, os.path.join(args.out, f"redo{i}.json"))
            return parse_vera(os.path.join(args.out, f"redo{i}.json"))
        with ThreadPoolExecutor(6) as ex:
            for v in ex.map(redo, range(len(batches))):
                desc.update(v.pop("_desc", {}))
                vera.update(v)
    print(f"veraPDF {len(outs)} files in {time.time()-t1:.0f}s ({len(missing)} revalidated)", file=sys.stderr, flush=True)
    for n, r in results.items():
        if n in vera:
            r.update(vera[n])
        elif r["exists"]:
            r["compliant"] = False
            r["rules"] = {"not-validated": 1}

    if not args.no_visual:
        t2 = time.time()
        tmproot = os.path.join(args.out, "tmp")
        os.makedirs(tmproot, exist_ok=True)

        def do_vis(n):
            if not results[n]["exists"]:
                return n, None
            tmp = os.path.join(tmproot, hashlib.md5(n.encode()).hexdigest()[:10])
            os.makedirs(tmp, exist_ok=True)
            try:
                return n, visual(args, src_of[n], os.path.join(pdfdir, n), tmp)
            except Exception as e:
                return n, {"error": str(e)[:200], "diff": None}

        with ThreadPoolExecutor(args.jobs) as ex:
            for n, v in ex.map(do_vis, list(results)):
                if v:
                    results[n]["visual"] = v
        print(f"visual in {time.time()-t2:.0f}s", file=sys.stderr, flush=True)

    json.dump({"results": results, "desc": desc}, open(os.path.join(args.out, "results.json"), "w"), indent=1)
    summarize(results, desc, args)


def summarize(results, desc, args):
    n = len(results)
    conv = sum(1 for r in results.values() if r.get("exists"))
    comp = sum(1 for r in results.values() if r.get("compliant"))
    vis = [r["visual"]["diff"] for r in results.values() if r.get("visual") and r["visual"].get("diff") is not None]
    vis_ok = sum(1 for v in vis if v < 0.5)
    both = sum(1 for r in results.values() if r.get("compliant") and r.get("visual", {}).get("diff", 100) is not None and r.get("visual", {}).get("diff", 100) < 0.5)
    secs = [r.get("secs", 0) for r in results.values() if r.get("secs") is not None]
    print(f"\n## {args.out} ({args.flavour})\n")
    print("| files | converted | veraPDF compliant | visually unchanged (<0.5% px) | compliant and unchanged | median s |")
    print("|---|---|---|---|---|---|")
    secs.sort()
    med = secs[len(secs) // 2] if secs else 0
    print(f"| {n} | {conv} | {comp} ({100*comp/max(n,1):.1f}%) | {vis_ok}/{len(vis)} | {both} ({100*both/max(n,1):.1f}%) | {med:.2f} |")
    cnt = collections.Counter()
    for r in results.values():
        for k in r.get("rules", {}):
            cnt[k] += 1
    if cnt:
        print("\n| rule | files | description |\n|---|---|---|")
        for k, c in cnt.most_common(40):
            print(f"| {k} | {c} | {desc.get(k, '')} |")
    nos = [r for r in results.values() if r.get("visual") and r["visual"].get("diff") is not None and not r.get("substituted")]
    if any("substituted" in r for r in results.values()):
        ok = sum(1 for r in nos if r["visual"]["diff"] < 0.5)
        sub = sum(1 for r in results.values() if r.get("substituted"))
        print(f"\nfiles with every font embedded already: {len(nos)}; visually unchanged {ok} ({100*ok/max(len(nos),1):.1f}%). files needing substitute fonts: {sub}")
        bad = sorted(((r["visual"]["diff"], k) for k, r in results.items() if r.get("visual") and r["visual"].get("diff") and r["visual"]["diff"] >= 0.5 and not r.get("substituted")), reverse=True)
        print("changed without substitution: " + ", ".join(f"{k}:{d}" for d, k in bad[:25]))
    fails = [k for k, r in results.items() if not r.get("exists")]
    if fails:
        print(f"\nconversion failures ({len(fails)}): " + ", ".join(f"{k}:{results[k].get('err','')[:60]}" for k in fails[:15]))
    bad_vis = sorted(((r["visual"]["diff"], k) for k, r in results.items() if r.get("visual") and r["visual"].get("diff") and r["visual"]["diff"] >= 0.5), reverse=True)
    if bad_vis:
        print(f"\nvisual changes ({len(bad_vis)}): " + ", ".join(f"{k}:{d}" for d, k in bad_vis[:20]))


if __name__ == "__main__":
    main()
