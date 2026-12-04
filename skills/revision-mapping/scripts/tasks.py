"""Split the residue of one or more drafts into worker task files.

usage: python tasks.py REV [REV ...] [--cap 140] [--only PREFIX,PREFIX] [--kinds class,field,method]

--kinds limits the items (e.g. names only, params/locals in a later wave).

--only keeps classes whose mapped path starts with one of the prefixes (e.g.
jagex5/toolkit,jagex5/dash3d for a draw-path wave); unnamed classes match the prefix "?".

Reads WORK/residue-REV.json and WORK/merged-REV.tsv for each revision and writes
WORK/tasks/tNN.md plus WORK/tasks/index.json. Items are grouped by class *identity* (its mapped
name), so one worker names the same class in every revision of the run and keeps the names
consistent. A class bigger than the cap is split by method (mapped name + arity, again the same
across revisions); a unit still bigger than 1.4x the cap is split into adjacent-revision pairs.
Units are bin-packed into tasks of about --cap items.

Item tags: MISSING (no name), CONFLICT (two sources disagree, from members that do not
correspond), VERIFY (named by the secondary source only), DUPLICATE (a name used twice in a scope).
"""
import json
import re
import sys
from collections import defaultdict

from common import WORK, read_tsv, view_class_name

args = sys.argv[1:]
cap = int(args[args.index("--cap") + 1]) if "--cap" in args else 140
only = args[args.index("--only") + 1].split(",") if "--only" in args else None
kinds = set(args[args.index("--kinds") + 1].split(",")) if "--kinds" in args else None
revs = [a for i, a in enumerate(args) if not a.startswith("--") and (i == 0 or args[i - 1] not in ("--cap", "--only", "--kinds"))]
if not revs:
    sys.exit(__doc__)

units = defaultdict(list)
cls_names = {}
view_names = {}
for rev in revs:
    r = json.load(open(WORK / f"residue-{rev}.json", encoding="utf8"))
    merged = read_tsv(WORK / f"merged-{rev}.tsv")
    for k, c in merged.items():
        if k[0] == "class":
            cls_names[(rev, k[1])] = c[6]
    view = WORK / f"view-{rev}.tsv"
    if view.is_file():
        view_names.update({(rev, k[1]): c[6] for k, c in read_tsv(view).items() if k[0] == "class"})

    def ident(cls):
        return cls_names.get((rev, cls), f"?{rev}:{cls}")

    def add(tag, kind, key, note=""):
        if kinds and kind not in kinds:
            return
        cls = key[0] if kind != "class" else key[0]
        units[ident(cls)].append({"rev": rev, "tag": tag, "kind": kind, "key": key, "note": note})

    for kind, lst in r["missing"].items():
        for it in lst:
            add("MISSING", kind, it.split("|"))
    for c in r["conflicts"]:
        p = c["key"].split("|")
        add("CONFLICT", p[0], p[1:], f"primary {c['primary']!r} (from {c.get('primary_source')}); "
                                    f"secondary {c['secondary']!r} (from {c.get('secondary_source')})")
    for k in r.get("secondary_only", []):
        p = k.split("|")
        row = merged.get(tuple(p))
        add("VERIFY", p[0], p[1:], f"named {row[6] if row else '?'!r} by the secondary source only")
    for d in r["duplicates"]:
        k0 = d["keys"][0].split("|")
        add("DUPLICATE", k0[0], k0[1:], f"name {d['name']!r} used by: " + ", ".join(d["keys"]))


def method_unit(u, item, rev_merged={}):
    if item["kind"] in ("field", "class"):
        return f"{u}#fields"
    key = item["key"]
    rows = rev_merged.setdefault(item["rev"], read_tsv(WORK / f"merged-{item['rev']}.tsv"))
    row = rows.get(("method", key[0], key[1], key[2], "", ""))
    arity = len(re.findall(r"\[*(?:L[^;]+;|[BCDFIJSZ])", key[2][1:key[2].index(")")])) if ")" in key[2] else 0
    return f"{u}#{row[6].split('.')[-1]}/{arity}" if row and row[6] else f"{u}#{item['rev']}:{key[1]}{key[2]}"


if only:
    for u in list(units):
        if not any(u.startswith(p) for p in only):
            del units[u]
for u in [u for u in units if len(units[u]) > cap]:
    items = units.pop(u)
    for it in items:
        units[method_unit(u, it)].append(it)
for u in [u for u in units if len(units[u]) > cap * 1.4]:
    items = units.pop(u)
    for i in range(0, len(revs), 2):
        pair = revs[i:i + 2]
        units[f"{u}@{'+'.join(pair)}"] = [it for it in items if it["rev"] in pair]

# first-fit decreasing over the bins that still have room (full ones leave the search)
bins, open_bins = [], []
for u in sorted(units, key=lambda u: -len(units[u])):
    n = len(units[u])
    for b in open_bins:
        if b[0] + n <= cap:
            b[0] += n; b[1].append(u)
            if b[0] > cap - 3:
                open_bins.remove(b)
            break
    else:
        b = [n, [u]]
        bins.append(b)
        if n <= cap - 3:
            open_bins.append(b)
    if len(open_bins) > 64:
        open_bins.pop(0)
if len(bins) > 1 and bins[-1][0] < cap // 10:
    small = bins.pop()
    bins[-1][0] += small[0]; bins[-1][1] += small[1]

(WORK / "tasks").mkdir(exist_ok=True)
index = []
for n, (size, us) in enumerate(bins, 1):
    tid = f"t{n:02d}"
    lines = [f"# Task {tid}: {size} items", "", "Units: " + ", ".join(us), ""]
    for rev in revs:
        its = [it for u in us for it in units[u] if it["rev"] == rev]
        if not its:
            continue
        lines += [f"## {rev}  (write rows to frag/{rev}/{tid}.tsv)", ""]
        by_cls = defaultdict(list)
        for it in its:
            by_cls[it["key"][0]].append(it)
        for cls, lst in by_cls.items():
            name = cls_names.get((rev, cls), "")
            generated_name = view_names.get((rev, cls), name or view_class_name(cls))
            lines.append(f"### {cls} = {name or '?'}   TS: view{rev}/src/{generated_name}.ts")
            for it in lst:
                key, kind = it["key"], it["kind"]
                ph = {"field": f"F_{key[1]}" if len(key) > 1 else "", "param": f"P{key[3]}" if len(key) > 3 else "",
                      "local": f"L{key[3]}_{key[4]}" if len(key) > 4 else "", "method": f"M_{key[1]}_<n>" if len(key) > 1 else ""}.get(kind, "")
                ph = f"  (placeholder {ph})" if it["tag"] == "MISSING" and ph else ""
                lines.append(f"- {it['tag']} {kind} {'|'.join(key)}{ph}" + (f" -- {it['note']}" if it["note"] else ""))
            lines.append("")
    (WORK / "tasks" / f"{tid}.md").write_text("\n".join(lines), encoding="utf8")
    index.append({"id": tid, "size": size, "units": us})
json.dump(index, open(WORK / "tasks" / "index.json", "w"), indent=1)
for t in index:
    print(t["id"], t["size"], ", ".join(t["units"])[:150])
