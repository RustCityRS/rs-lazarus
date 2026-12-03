"""Drop a mapping's name collisions so they fall back to default names (run before check.py on a
machine-made draft). Collisions caught:
  1. one mapped name on different methods visible in one class (declared there or inherited):
     lazarus renames one of them in some classes only, and overrides stop matching;
  2. statics relocated to one target class under one name;
  3. a field named like a method of its class or an ancestor (mapped name, or a real name the jar
     keeps such as iterator/run), which makes calls on it resolve to the field.

usage: python prune.py REV MAPPING [--out OUT]   (OUT defaults to MAPPING, rewritten in place)
"""
import sys
from collections import defaultdict
from pathlib import Path

from common import load_jar, read_rows, work_path, write_rows

args = sys.argv[1:]
if len(args) < 2:
    sys.exit(__doc__)
rev, path = args[0], work_path(args[1])
out = work_path(args[args.index("--out") + 1]) if "--out" in args else path
jar = load_jar(rev)
cls = {c["name"]: c for c in jar["classes"]}
rows = read_rows(path)
mstatic = {(c, m["name"], m["desc"]): m["static"] for c, cl in cls.items() for m in cl["methods"]}
fstatic = {(c, f["name"], f["desc"]): f["static"] for c, cl in cls.items() for f in cl["fields"]}
cname = {r[1]: r[6] for r in rows if r[0] == "class"}


def ancestors(c):
    out_, stack = [], [c]
    while stack:
        x = stack.pop()
        if x in out_ or x not in cls:
            continue
        out_.append(x)
        stack.extend([cls[x]["super"]] + cls[x]["interfaces"])
    return out_


def split(name):
    t, _, n = name.rpartition(".")
    return (t or None), n


drop = set()
inst = [r for r in rows if r[0] == "method" and not mstatic.get((r[1], r[2], r[3]), True)]
by_class = defaultdict(list)
for r in inst:
    by_class[r[1]].append(r)
for c in cls:
    anc = ancestors(c)
    seen = defaultdict(set)
    for a in anc:
        for r in by_class.get(a, []):
            seen[split(r[6])[1]].add((r[2], r[3]))
    for n, sigs in seen.items():
        if len(sigs) > 1:
            for a in anc:
                for r in by_class.get(a, []):
                    if split(r[6])[1] == n:
                        drop.add(id(r))
target = defaultdict(list)
for r in rows:
    if (r[0] == "method" and mstatic.get((r[1], r[2], r[3]))) or (r[0] == "field" and fstatic.get((r[1], r[2], r[3]))):
        t, n = split(r[6])
        target[(r[0], t or cname.get(r[1], r[1]), n)].append(r)
for rs in target.values():
    if len(rs) > 1:
        drop.update(id(r) for r in rs)
method_names = defaultdict(set)
for r in inst:
    method_names[r[1]].add(split(r[6])[1])
for c, cl in cls.items():
    for m in cl["methods"]:
        if len(m["name"]) > 3 and not m["name"].startswith("<"):
            method_names[c].add(m["name"])
for r in rows:
    if r[0] == "field" and not fstatic.get((r[1], r[2], r[3]), True):
        if any(r[6] in method_names.get(a, ()) for a in ancestors(r[1])):
            drop.add(id(r))
dropped_methods = {(r[1], r[2], r[3]) for r in rows if id(r) in drop and r[0] == "method"}
keep = [r for r in rows if id(r) not in drop and not (r[0] in ("param", "local") and (r[1], r[2], r[3]) in dropped_methods)]
write_rows(out, keep)
print(f"{rev}: dropped {len(rows) - len(keep)} rows ({len(drop)} colliding names, plus their params/locals) -> {out}")
