"""Drop the rows of never-called methods from a mapping (they are left out of the output anyway).

usage: python dropdead.py REV MAPPING [--out OUT]   (OUT defaults to WORK/nodead-REV.tsv)

Workers (and carried-over drafts) sometimes name a dead obfuscator copy next to its live twin; the
two then collide in prune.py and the live name is lost. Only methods that common.dead_methods
proves dead (and the fresh matcher's t_dead_methods list) lose their method, param, local and
sync rows. Natives, real names and constructors are never touched.
"""
import glob
import json
import sys

from common import WORK, dead_methods, load_jar, read_rows, work_path, write_rows

args = sys.argv[1:]
if len(args) < 2:
    sys.exit(__doc__)
rev, path = args[0], work_path(args[1])
out = work_path(args[args.index("--out") + 1]) if "--out" in args else WORK / f"nodead-{rev}.tsv"
jar = load_jar(rev)
dead = dead_methods(jar)
for p in glob.glob(str(WORK / f"d-{rev}-from-*.match.json")):
    dead |= set(json.load(open(p, encoding="utf8")).get("t_dead_methods", []))
rows = read_rows(path)
keep, dropped = [], 0
for r in rows:
    if r[0] in ("method", "param", "local", "sync", "maybe_async") and f"{r[1]}|{r[2]}|{r[3]}" in dead and not r[2].startswith("<"):
        if r[0] == "method":
            dropped += 1
        continue
    keep.append(r)
write_rows(out, keep)
print(f"{rev}: dropped {dropped} method rows of never-called methods (and their params/locals) -> {out}")
