"""Merge one or two matcher drafts of a revision and list what is left for the workers.

usage: python merge.py REV --primary SRC [--secondary SRC2] [--same SRC2-to-SRC.match.json]
       python merge.py REV --primary file:PATH --secondary SRC   (an existing mapping as the base)

Reads WORK/d-REV-from-SRC.tsv (+ .match.json) and optionally WORK/d-REV-from-SRC2.tsv. The primary
draft wins; the secondary fills gaps, never giving a method's variable a name it already has.
Where both name a key differently: if the two source members correspond (--same: a match of SRC2
to SRC, `python match.py SRC2 SRC --out WORK/same`), the hand-made mappings just call one thing two
names, so the primary name stays; otherwise it is a CONFLICT for a worker.
Applet rows come from the revision's own mapping/skeleton (clients/REV/mapping.tsv), worded as in
the source mappings where they name the same parameter.
A class whose members got names but which has no class pair itself (a holder of scattered statics)
gets a placeholder class row, ROOT/statics/Statics_<cls>.
Writes WORK/merged-REV.tsv and WORK/residue-REV.json: conflicts, duplicate names, rows only the
secondary supplied, and everything still unnamed. The residue skips bundled third-party
libraries, never-called methods and unused statics.
"""
import json
import re
import sys
from collections import Counter, defaultdict

from deadcode import is_obfuscated_name
from common import WORK, client_dir, dead_methods, is_bundled_library, load_jar, read_tsv, row_key, unused_statics, work_path, write_rows

JUNK = re.compile(r"^field\d+$")
args = sys.argv[1:]
if not args or "--primary" not in args:
    sys.exit(__doc__)
rev = args[0]
p_src = args[args.index("--primary") + 1]
s_src = args[args.index("--secondary") + 1] if "--secondary" in args else None
same_path = args[args.index("--same") + 1] if "--same" in args else None

p_file = p_src[5:] if p_src.startswith("file:") else None
P = read_tsv(work_path(p_file) if p_file else WORK / f"d-{rev}-from-{p_src}.tsv")
Q = read_tsv(WORK / f"d-{rev}-from-{s_src}.tsv") if s_src else {}
dead, src_of = set(), {}
for src in ([] if p_file else [p_src]) + ([s_src] if s_src else []):
    mm = json.load(open(WORK / f"d-{rev}-from-{src}.match.json", encoding="utf8"))
    dead |= set(mm.get("t_dead_methods", []))
    for kind in ("fields", "methods"):
        for s_, (t_, sc) in mm[kind].items():
            src_of[(src, t_)] = s_
same = {}
if same_path:
    v = json.load(open(work_path(same_path), encoding="utf8"))
    same = {s_: t_ for kind in ("fields", "methods") for s_, (t_, sc) in v[kind].items()}

merged, origin, conflicts, renames = {}, {}, [], 0
for k, row in P.items():
    if k[0] != "applet":
        merged[k], origin[k] = row, p_src
var_names = defaultdict(set)
for k, row in merged.items():
    if k[0] in ("param", "local"):
        var_names[k[1:4]].add(row[6])
for k, row in Q.items():
    if k[0] == "applet":
        continue
    if k not in merged:
        if k[0] in ("param", "local"):
            if row[6] in var_names[k[1:4]]:
                continue
            var_names[k[1:4]].add(row[6])
        merged[k], origin[k] = row, s_src
    elif merged[k][6] != row[6] and not (JUNK.match(merged[k][6]) and JUNK.match(row[6])):
        mk = "|".join(k[1:4])
        a, b = src_of.get((p_src, mk)), src_of.get((s_src, mk))
        if a and b and same.get(b) == a:
            renames += 1
            continue
        conflicts.append({"key": "|".join(k), "primary": merged[k][6], "secondary": row[6],
                          "primary_source": a, "secondary_source": b})

# applet rows: the parameters this revision reads, worded as the sources word them
own = client_dir(rev) / "mapping.tsv"
srcs = [read_tsv(client_dir(s) / "mapping.tsv") for s in [p_src, s_src] if s and not s.startswith("file:") and (client_dir(s) / "mapping.tsv").exists()]
if own.exists():
    for k, row in read_tsv(own).items():
        if k[0] == "applet":
            merged[k] = next((s[k] for s in srcs if k in s), row)

# A class with named members but no class row (an unpaired holder of scattered statics, whose
# statics were matched one by one): lazarus needs the class row, so it gets ROOT/statics/Statics_<cls>.
roots = Counter(row[6].split("/")[0] for k, row in merged.items() if k[0] == "class" and "/" in row[6])
root = roots.most_common(1)[0][0] if roots else "statics"
taken = {row[6] for k, row in merged.items() if k[0] == "class"}
for cn in sorted({k[1] for k in merged if k[0] not in ("class", "applet")} - {k[1] for k in merged if k[0] == "class"}):
    name = f"{root}/statics/Statics_{cn}"
    while name in taken:
        name += "_"
    taken.add(name)
    merged[("class", cn, "", "", "", "")] = ["class", cn, "", "", "", "", name, "holder of scattered statics (no class pair)"]

dups = []
scope = defaultdict(list)
for k, row in merged.items():
    if k[0] == "field":
        scope[("field", k[1])].append((row[6], k))
    elif k[0] == "param":
        scope[("param", k[1], k[2], k[3])].append((row[6], k))
for s, items in scope.items():
    for n, c in Counter(n for n, _ in items).items():
        if c > 1:
            dups.append({"scope": "|".join(s), "name": n, "keys": ["|".join(k) for nn, k in items if nn == n]})

jar = load_jar(rev)
dead |= dead_methods(jar)
unused = unused_statics(jar, dead)   # never emitted: no name needed
missing = defaultdict(list)
for c in jar["classes"]:
    cn = c["name"]
    if is_bundled_library(cn):
        continue
    if ("class", cn, "", "", "", "") not in merged:
        missing["class"].append(cn)
    for f in c["fields"]:
        if ("field", cn, f["name"], f["desc"], "", "") not in merged and f"{cn}|{f['name']}|{f['desc']}" not in unused:
            missing["field"].append(f"{cn}|{f['name']}|{f['desc']}")
    for m in c["methods"]:
        mk = (cn, m["name"], m["desc"])
        if "|".join(mk) in dead:
            continue
        if ("method",) + mk + ("", "") not in merged and m["name"] != "<init>" and is_obfuscated_name(m["name"]):
            missing["method"].append("|".join(mk))
        for s in m["entry_slots"][(0 if m["static"] else 1):]:
            if ("param",) + mk + (str(s), "") not in merged:
                missing["param"].append("|".join(mk) + f"|{s}")
        for w in m["webs"]:
            if not w["entry"] and ("local",) + mk + (str(w["slot"]), str(w["start"])) not in merged:
                missing["local"].append("|".join(mk) + f"|{w['slot']}|{w['start']}")

write_rows(WORK / f"merged-{rev}.tsv", merged.values())
json.dump({"conflicts": conflicts, "duplicates": dups, "missing": missing,
           "secondary_only": ["|".join(k) for k, o in origin.items() if s_src and o == s_src]},
          open(WORK / f"residue-{rev}.json", "w", encoding="utf8"), indent=1)
print(f"{rev}: rows {dict(Counter(k[0] for k in merged))} | renames kept as {p_src}: {renames} | "
      f"conflicts {len(conflicts)} | duplicate names {len(dups)} | missing {({k: len(v) for k, v in missing.items()})}")
