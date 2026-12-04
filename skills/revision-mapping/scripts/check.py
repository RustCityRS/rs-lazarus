"""Decompile clients/REV with a mapping and type-check the result: the gate every draft must pass.

usage: python check.py REV MAPPING [--out DIR] [--async-report FILE]

DIR defaults to WORK/check-REV (never the repo's out/). clients/REV/loader.jar is passed as the
overlay when present. Needs zig for the WASM kernels: on PATH, or env ZIG=<path to zig>.
Prints the decompile's exit code, lazarus's warnings/notes (dead code, sync notes, unused rows)
and the number of TypeScript errors; the logs sit next to DIR (DIR.decompile.log, DIR.tsc.log).
--async-report writes lazarus's LAZARUS_ASYNC_REPORT (why each method is async; see seedblame.py).
"""
import os
import re
import subprocess
import sys
from pathlib import Path

from common import REPO, WORK, client_dir, lazarus_exe, work_path

args = sys.argv[1:]
if len(args) < 2:
    sys.exit(__doc__)
rev, mapping = args[0], work_path(args[1]).resolve()
out = work_path(args[args.index("--out") + 1]).resolve() if "--out" in args else WORK / f"check-{rev}"
env = dict(os.environ)
if "--async-report" in args:
    env["LAZARUS_ASYNC_REPORT"] = str(work_path(args[args.index("--async-report") + 1]).resolve())
std_rel = os.path.relpath(REPO / "std", out).replace(os.sep, "/")
cmd = [str(lazarus_exe()), "decompile", str(client_dir(rev) / "client.jar"), "-o", str(out), "--rev", rev,
       "-m", str(mapping), "--std-path", std_rel]
if (client_dir(rev) / "loader.jar").exists():
    cmd += ["--overlay", str(client_dir(rev) / "loader.jar")]
if env.get("ZIG"):
    cmd += ["--zig", env["ZIG"]]
log = Path(str(out) + ".decompile.log")
with open(log, "w", encoding="utf8") as fh:
    code = subprocess.run(cmd, stdout=fh, stderr=subprocess.STDOUT, env=env).returncode
text = log.read_text(encoding="utf8", errors="replace")
print(f"{rev}: decompile exit {code} (log {log})")
for line in text.splitlines():
    if re.search(r"warning|note:|dead code|Methods:|error", line, re.I):
        print("  " + line.strip()[:220])
if code != 0:
    sys.exit(f"{rev}: decompile failed; nothing to type-check")
if not (out / "node_modules").exists():
    subprocess.run(["bun", "install"], cwd=out, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, shell=os.name == "nt")
tsc = REPO / "std" / "node_modules" / "typescript" / "bin" / "tsc"
tlog = Path(str(out) + ".tsc.log")
with open(tlog, "w", encoding="utf8") as fh:
    subprocess.run(["node", str(tsc), "--noEmit", "-p", str(out)], stdout=fh, stderr=subprocess.STDOUT)
errors = [l for l in tlog.read_text(encoding="utf8", errors="replace").splitlines() if "error TS" in l]
print(f"{rev}: {len(errors)} TypeScript errors (log {tlog})")
for e in errors[:25]:
    print("  " + e[:220])
sys.exit(1 if code or errors else 0)
