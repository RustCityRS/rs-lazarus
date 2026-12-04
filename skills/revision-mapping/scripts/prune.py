"""Drop a mapping's name collisions so they fall back to default names (run before check.py on a
machine-made draft). Collisions caught:
  1. one mapped name on different methods visible in one class (declared there or inherited):
     lazarus renames one of them in some classes only, and overrides stop matching;
  2. statics relocated to one target class under one name;
  3. a field named like a method of its class or an ancestor (mapped name, or a real name the jar
     keeps such as iterator/run), which makes calls on it resolve to the field;
  4. a field named like a field of an ancestor of the class it ends up in (same static-ness;
     statics judged by their relocation target): TypeScript wants `override` there (TS4114). The
     descendant's name goes, the ancestor's stays.

usage: python prune.py REV MAPPING [--out OUT]   (OUT defaults to MAPPING, rewritten in place)

Pruning WORK/merged-REV.tsv in place also adds what it drops to WORK/residue-REV.json's missing
lists, so tasks.py hands those items to workers.
"""
import json
import sys
from collections import defaultdict
from pathlib import Path

from common import WORK, load_jar, read_rows, work_path, write_rows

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
inst = [r for r in rows if r[0] == "method" and not mstatic.get((r[1], r[2], r[3]), True)
        and r[2] not in ("<init>", "<clinit>")]   # constructors keep their own name in every class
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
by_name = {v: k for k, v in cname.items()}
fields_at = defaultdict(dict)   # (final obf class, static) -> name -> row
for r in rows:
    if r[0] == "field" and id(r) not in drop and (r[1], r[2], r[3]) in fstatic:
        st = fstatic[(r[1], r[2], r[3])]
        t, n = split(r[6])
        owner = by_name.get(t, None) if (st and t) else r[1]
        if owner:
            fields_at[(owner, st)].setdefault(n, r)
for (owner, st), names in fields_at.items():
    for a in ancestors(owner)[1:]:
        for n, r in names.items():
            if n in fields_at.get((a, st), {}):
                drop.add(id(r))
dropped_methods = {(r[1], r[2], r[3]) for r in rows if id(r) in drop and r[0] == "method"}
keep = [r for r in rows if id(r) not in drop and not (r[0] in ("param", "local") and (r[1], r[2], r[3]) in dropped_methods)]
write_rows(out, keep)
residue = WORK / f"residue-{rev}.json"
if out == path and path.resolve() == (WORK / f"merged-{rev}.tsv").resolve() and residue.exists():
    res = json.load(open(residue, encoding="utf8"))
    kept = {tuple(r[:6]) for r in keep}
    for r in rows:
        if tuple(r[:6]) in kept or r[0] not in ("class", "field", "method", "param", "local"):
            continue
        item = "|".join(r[1:4]) if r[0] in ("field", "method") else r[1] if r[0] == "class" else             "|".join(r[1:5]) if r[0] == "param" else "|".join(r[1:6])
        lst = res["missing"].setdefault(r[0], [])
        if item not in lst:
            lst.append(item)
    json.dump(res, open(residue, "w", encoding="utf8"), indent=1)
print(f"{rev}: dropped {len(rows) - len(keep)} rows ({len(drop)} colliding names, plus their params/locals) -> {out}")
