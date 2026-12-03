"""Flag relocated statics whose initialisation order can change (review before trusting a mapping).

usage: python clinit_deps.py REV MAPPING [--all]

A relocation row (`Target/Class.name`) moves a static *and its initialiser* out of the class whose
<clinit> set it into Target's initialisation. Java runs a class's <clinit> on first use, in field
order; lazarus keeps that order per class (module-level initialisers ordered by imports, or a lazy
`$clinit()` with guards at use sites for classes in cycles). Moving the initialiser changes WHEN it
runs relative to everything else. That is harmless for constants, and wrong when the initialiser:
  - reads another static that now initialises later (sees 0/null) or earlier (sees a newer value);
  - constructs objects or calls methods that touch statics (instances that register themselves in
    a static list or table, where order is identity: protocol/command ids, type lists; a shared
    Random or counter; reading config or time).

For every static the mapping relocates, this finds its initialiser segment in the original
<clinit> (the instructions since the previous static store) and reports reads of statics that end
up in a different class than this one's target, and calls to constructors/methods that themselves
read or write statics or call static methods (plain `new X(constants)` is not reported). Default: only the
risky ones; --all lists every relocated static with an initialiser.
How to settle a flag: keep the static with its group (same target as what it reads and what reads
it), or leave it in its original class; then compare startup values against a build without
relocations (strip_targets.py) for anything with side effects.
"""
import sys
from collections import defaultdict

from common import load_jar, read_rows, work_path

args = sys.argv[1:]
if len(args) < 2:
    sys.exit(__doc__)
rev, mpath = args[0], work_path(args[1])
show_all = "--all" in args
jar = load_jar(rev)
classes = {c["name"]: c for c in jar["classes"]}
rows = read_rows(mpath)
cname = {r[1]: r[6] for r in rows if r[0] == "class"}
target_of = {}
for r in rows:
    if r[0] == "field":
        t, _, n = r[6].rpartition(".")
        target_of[(r[1], r[2], r[3])] = t if t else cname.get(r[1], r[1])


def final_class(owner, name, desc):
    return target_of.get((owner, name, desc), cname.get(owner, owner))


def resolve(owner, name, desc):
    o = owner
    while o in classes:
        if any(f["name"] == name and f["desc"] == desc for f in classes[o]["fields"]):
            return o
        o = classes[o]["super"]
    return owner


# a callee "has effects" if it touches statics or calls static methods (one level deep)
touches = {}
for c in jar["classes"]:
    for m in c["methods"]:
        touches[(c["name"], m["name"], m["desc"])] = bool(m["body"]) and any(
            o in ("GetStatic", "PutStatic", "InvokeStatic") and a and a[0] in classes for _, _, o, a in m["body"]["code"])


def has_effects(owner, name, desc):
    o = owner
    while o in classes:
        if (o, name, desc) in touches:
            return touches[(o, name, desc)]
        o = classes[o]["super"]
    return False


flags = 0
for c in jar["classes"]:
    cl = next((m for m in c["methods"] if m["name"] == "<clinit>" and m["body"]), None)
    if not cl:
        continue
    seg = []
    for pc, ln, op, arg in cl["body"]["code"]:
        if op == "PutStatic" and arg and arg[0] == c["name"]:
            key = (c["name"], arg[1], arg[2])
            here = final_class(*key)
            moved = key in target_of and "." in next((r[6] for r in rows if r[0] == "field" and (r[1], r[2], r[3]) == key), "")
            reads, calls = set(), set()
            for op2, a2 in seg:
                if op2 == "GetStatic" and a2 and a2[0] in classes:
                    o = resolve(*a2)
                    fc = final_class(o, a2[1], a2[2])
                    if fc != here:
                        reads.add(f"{fc}.{a2[1]}")
                elif op2.startswith("Invoke") and a2 and a2[0] in classes and has_effects(*a2):
                    calls.add(f"new {cname.get(a2[0], a2[0])}" if a2[1] == "<init>" else f"{cname.get(a2[0], a2[0])}.{a2[1]}{a2[2]}")
            if moved and (show_all or reads or calls):
                flags += 1
                print(f"{c['name']}.{arg[1]} -> {here}"
                      + (f"\n    reads statics initialised elsewhere: {', '.join(sorted(reads))}" if reads else "")
                      + (f"\n    calls/constructs: {', '.join(sorted(calls))[:300]}" if calls else ""))
            seg = []
        else:
            seg.append((op, arg))
print(f"{flags} relocated statics {'listed' if show_all else 'whose initialisation order can change'}")
