#!/usr/bin/env python3
"""U1: builds each variant of the stub on Linux, checks that it runs, and prints a table. From the repository's root:
devbox run -- python3 spikes/u1/measure.py"""
import json, re, statistics, subprocess, os, shutil, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
KEEP = HERE / "work"
PARTS = ["os", "sqlite", "zstd", "crypto", "text", "syntax", "ghostty", "tokio", "axum", "rustls", "quinn", "tcp"]
P = "CARGO_PROFILE_RELEASE_"
def feats(*parts): return ["json"] + [f for p in parts for f in ((p, "ring") if p in ("rustls", "quinn", "tcp") else (p,))]
V = {"empty": ([], {}), "base": (["json"], {})}
V |= {f"base+{p}": (feats(p), {}) for p in PARTS}
V |= {f"cum{i:02}+{p}": (feats(*PARTS[:i]), {}) for i, p in enumerate(PARTS, 1)}
V |= {"whole:no-big3": (["core", "syntax-small"], {}), "whole:grammars-Os": (["core"], {"config": 'profile.release.package.grammars.opt-level="s"'}),
      "whole:lto-fat+cgu1": (["core"], {P + "LTO": "fat", P + "CODEGEN_UNITS": "1"})}

def out(*cmd, **k): return subprocess.run(cmd, capture_output=True, text=True, check=True, **k).stdout

def sections(path):
    s = {m[1]: int(m[2]) for l in out("size", "-A", path).splitlines() if (m := re.match(r"(\.\S+)\s+(\d+)", l))}
    return s.get(".text", 0), sum(v for k, v in s.items() if re.match(r"\.(rodata|data)", k))

def zstd19(path): return len(subprocess.run(["zstd", "-19", "-q", "-c", path], capture_output=True, check=True).stdout)

def build(name):
    f, how = V[name]
    cmd = ["cargo", "build", "--quiet", "--manifest-path", str(HERE / "Cargo.toml"), "--release", "-j", "16", "-p", "u1", "--features", ",".join(f)]
    if "config" in how: cmd += ["--config", how["config"]]
    subprocess.run(cmd, check=True, env=os.environ | {k: v for k, v in how.items() if k.startswith("CARGO_")})
    kept = KEEP / name.replace(":", "_")
    shutil.copy2(HERE / "target/release/u1", kept)
    ran = out(str(kept), "all").strip().splitlines()[-1]
    code, data = sections(kept)
    return {"file": kept.stat().st_size, "code": code, "data": data, "zstd19": zstd19(kept), "ran": ran}

def start(name, runs=40):
    wall, rss = [], []
    for _ in range(runs):
        t = time.perf_counter(); p = subprocess.Popen([KEEP / name, "noop"]); _, st, ru = os.wait4(p.pid, 0); p.returncode = st
        assert st == 0
        wall.append((time.perf_counter() - t) * 1000); rss.append(ru.ru_maxrss)
    return round(statistics.median(wall), 2), statistics.median(rss)

KEEP.mkdir(exist_ok=True)
got = {}
for n in V:
    got[n] = build(n)
    g, b = got[n], got.get("base", got["empty"])
    print(f"{n:24}{g['file']:>10} {g['file'] - b['file']:>+10}  code {g['code']:>9}  data {g['data']:>9}  zstd19 {g['zstd19']:>9}  {g['ran']}", flush=True)
print("\ngrammar, bytes of code and data in its objects")
libs = max(HERE.glob("target/release/build/grammars-*/out"), key=lambda p: len(list(p.glob("libts_*.a"))))
rows = []
for a in libs.glob("libts_*.a"):
    n = [l.split() for l in out("size", "-t", a).splitlines()][-1]
    text = sum(int(m[1]) for l in out("size", "-A", a).splitlines() if (m := re.match(r"\.text\S*\s+(\d+)", l)))
    rows.append((int(n[0]) + int(n[1]), text, a.stem.removeprefix("libts_")))
for total, text, n in sorted(rows, reverse=True): print(f"{n:14}{total:>10}  of it code {text:>8}")
print("\nstart (median ms, KB resident):", {n: start(n) for n in ("empty", "base", "cum12+tcp")}, "load", os.getloadavg())
