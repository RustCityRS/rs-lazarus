"""Apply every WORK/frag/REV/*.tsv on top of WORK/merged-REV.tsv, validate, write WORK/final-REV.tsv.

usage: python apply.py REV [--quiet]

Fragments apply in name order with zz* files last (verifier and fix-up files override workers).
A field or method row whose name cell is "-" removes that name (and a method's param/local/async
rows), e.g. a name a carried-over draft put on a dead twin that collides with its live copy.
Reports, and drops, malformed rows and rows whose key does not exist in REV's jar (typos: keys
must be copied from show.py, never computed); reports keys two non-zz fragments name differently,
duplicate names (fields of a class, params of a method, class names, statics relocated to one
target under one name), and what is still unnamed
(never-called methods and statics nothing uses excluded: lazarus leaves them out). Lazarus refuses param and local rows
without their method's row: a constructor gets its `method` row added, any other method is reported.
"""
import glob
import json
import os
import re
import sys
from collections import Counter, defaultdict

from deadcode import is_obfuscated_name
from common import WORK, dead_methods, is_bundled_library, load_jar, read_rows, row_key, unused_statics, write_rows

KINDS = ("class", "field", "method", "param", "local", "applet", "jni", "sync", "maybe_async")
IDENT = re.compile(r"^[A-Za-z_$][A-Za-z0-9_$]*$")


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    rev = sys.argv[1]
    jar = load_jar(rev)
    classes = {c["name"]: c for c in jar["classes"]}
    fields = {(c, f["name"], f["desc"]) for c, cl in classes.items() for f in cl["fields"]}
    fields_static = {(c, f["name"], f["desc"]): f["static"] for c, cl in classes.items() for f in cl["fields"]}
    methods = {(c, m["name"], m["desc"]): m for c, cl in classes.items() for m in cl["methods"]}
    dead = dead_methods(jar)
    for p in glob.glob(str(WORK / f"d-{rev}-from-*.match.json")):
        dead |= set(json.load(open(p, encoding="utf8")).get("t_dead_methods", []))

    def valid_key(c):
        kind = c[0]
        if kind == "class":
            return c[1] in classes and not any(c[2:6])
        if kind == "field":
            return (c[1], c[2], c[3]) in fields and not c[4] and not c[5]
        m = methods.get((c[1], c[2], c[3]))
        if kind == "maybe_async":
            # Lazarus checks instance dispatch against the surviving classes and JDK overrides.
            return m is not None and not c[2].startswith("<") and not c[4] and not c[5]
        if kind in ("method", "sync"):
            return m is not None and not c[4] and not c[5]
        if kind == "jni":
            return (m is not None or (c[1], c[2], c[3]) in fields) and not c[4] and not c[5]
        if m is None or not c[4].isdigit():
            return False
        slot = int(c[4])
        if kind == "param":
            return not c[5] and slot in m["entry_slots"][(0 if m["static"] else 1):]
        if kind == "local":
            return c[5].isdigit() and any(not w["entry"] and w["slot"] == slot and w["start"] == int(c[5]) for w in m["webs"])
        return False

    base = {row_key(c): c for c in read_rows(WORK / f"merged-{rev}.tsv")}
    setter, problems, clashes, unname = {}, [], [], set()
    files = sorted(glob.glob(str(WORK / "frag" / rev / "*.tsv")), key=lambda p: (os.path.basename(p).startswith("zz"), p))
    for f in files:
        fn = os.path.basename(f)
        for n, line in enumerate(open(f, encoding="utf8").read().splitlines(), 1):
            if n == 1 and line.startswith("kind\t") or not line.strip():
                continue
            c = line.split("\t")
            if len(c) < 7 or len(c) > 8:
                problems.append(f"{fn}:{n}: expected 8 tab-separated cells, got {len(c)}")
                continue
            c = (c + [""] * 8)[:8]
            if c[0] not in KINDS or c[0] == "applet":
                problems.append(f"{fn}:{n}: kind {c[0]!r} is not something a fragment sets")
                continue
            if not valid_key(c):
                problems.append(f"{fn}:{n}: no such {c[0]} in {rev}'s jar: {'|'.join(c[1:6])}")
                continue
            name = c[6]
            if name == "-" and c[0] in ("field", "method"):
                # Unnaming a method also drops its parameter, local and async annotations.
                unname.add(row_key(c))
                continue
            if c[0] not in ("sync", "maybe_async"):
                special = c[0] == "method" and name == c[2] and name in ("<init>", "<clinit>")
                simple = name.split("/")[-1].split(".")[-1]
                if not special and (not simple or not IDENT.match(simple)):
                    problems.append(f"{fn}:{n}: bad name {name!r}")
                    continue
            k = row_key(c)
            if k in setter and setter[k][1] != name and not fn.startswith("zz"):
                clashes.append(f"{'|'.join(k)}: {setter[k][0]} says {setter[k][1]!r}, {fn} says {name!r}")
            setter[k] = (fn, name)
            base[k] = c

    for k in unname:
        base.pop(k, None)
        if k[0] == "method":
            for kk in [kk for kk in base if kk[0] in ("param", "local", "sync", "maybe_async") and kk[1:4] == k[1:4]]:
                del base[kk]

    dups = []
    scope = defaultdict(list)
    cname = {k[1]: c[6] for k, c in base.items() if k[0] == "class"}
    for k, c in base.items():
        # statics land in their relocation target: two with one target and name collide there
        static = (fields_static.get(k[1:4]) if k[0] == "field" else
                  methods[k[1:4]]["static"] if k[0] == "method" and k[1:4] in methods else False)
        if static and k[2] != "<clinit>":
            t, _, n = c[6].rpartition(".")
            scope[(f"static {k[0]}s of", t or cname.get(k[1], k[1]))].append((n, k))
        if k[0] == "field":
            scope[("fields of", k[1])].append((c[6], k))
        elif k[0] == "param":
            scope[("params of", k[1], k[2], k[3])].append((c[6], k))
        elif k[0] == "class":
            scope[("classes",)].append((c[6], k))
    # classes and relocation targets with one simple name bundle as two exports of one name
    simple = defaultdict(set)
    for k, c in base.items():
        if k[0] == "class":
            simple[c[6].split("/")[-1]].add(c[6])
        elif k[0] in ("field", "method") and "." in c[6]:
            simple[c[6].rpartition(".")[0].split("/")[-1]].add(c[6].rpartition(".")[0])
    for n, paths in simple.items():
        if len(paths) > 1:
            dups.append(f"classes and targets named {n!r}: " + ", ".join(sorted(paths)))
    for s, items in scope.items():
        for n, cc in Counter(n for n, _ in items).items():
            if cc > 1:
                dups.append(f"{' '.join(s)}: {n!r} x{cc}: " + ", ".join("|".join(k[1:6]) for nn, k in items if nn == n))

    unused = unused_statics(jar, dead)   # lazarus does not emit them
    missing, miss_ex = Counter(), defaultdict(list)
    for cn, cl in classes.items():
        if is_bundled_library(cn):
            continue
        if ("class", cn, "", "", "", "") not in base:
            missing["class"] += 1; miss_ex["class"].append(cn)
        for f in cl["fields"]:
            if ("field", cn, f["name"], f["desc"], "", "") not in base and f"{cn}|{f['name']}|{f['desc']}" not in unused:
                missing["field"] += 1; miss_ex["field"].append(f"{cn}|{f['name']}|{f['desc']}")
        for m in cl["methods"]:
            mk = (cn, m["name"], m["desc"])
            if "|".join(mk) in dead:
                continue
            if ("method",) + mk + ("", "") not in base and m["name"] != "<init>" and is_obfuscated_name(m["name"]):
                missing["method"] += 1; miss_ex["method"].append("|".join(mk))
            for s in m["entry_slots"][(0 if m["static"] else 1):]:
                if ("param",) + mk + (str(s), "") not in base:
                    missing["param"] += 1; miss_ex["param"].append("|".join(mk) + f"|{s}")
            for w in m["webs"]:
                if not w["entry"] and ("local",) + mk + (str(w["slot"]), str(w["start"])) not in base:
                    missing["local"] += 1; miss_ex["local"].append("|".join(mk) + f"|{w['slot']}|{w['start']}")

    # lazarus refuses a param or local row without its method's row. A constructor keeps its own
    # name, so it gets the row here; any other method needs a name first.
    orphans = []
    methods = {k[1:4] for k in base if k[0] == "method"}
    for k in [k for k in base if k[0] in ("param", "local") and k[1:4] not in methods]:
        if k[1:4] in methods:
            continue
        if k[2] in ("<init>", "<clinit>"):
            base[("method",) + k[1:4] + ("", "")] = ["method", *k[1:4], "", "", k[2], ""]
            methods.add(k[1:4])
        else:
            orphans.append("|".join(k[1:6]))

    write_rows(WORK / f"final-{rev}.tsv", base.values())
    print(f"{rev}: wrote {WORK / f'final-{rev}.tsv'} ({len(base)} rows); fragment rows applied: {len(setter)}")
    for title, items in (("invalid fragment rows (dropped)", problems), ("keys two fragments name differently", clashes), ("duplicate names", dups),
                         ("params/locals of a method with no name (lazarus refuses them)", orphans)):
        print(f"  {title}: {len(items)}")
        for p in items[:60]:
            print("    " + p)
    print(f"  still unnamed: {dict(missing)}")
    if "--quiet" not in sys.argv:
        for kind, ex in miss_ex.items():
            print(f"    {kind}: " + ", ".join(ex[:15]) + (" ..." if len(ex) > 15 else ""))


if __name__ == "__main__":
    main()
