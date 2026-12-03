"""Override families whose members carry different names in a mapping.

usage: python families.py REV [MAPPING] [--all] [--out FILE]

A family is a set of instance methods tied together by overriding or implementing (same obfuscated
name and descriptor along an inheritance chain). lazarus gives a family one name, so two workers
naming two members of one family differently is a conflict that apply.py cannot see (different
keys). MAPPING defaults to WORK/final-REV.tsv. Prints each family that has two or more different
names, with its members, and writes WORK/families-REV.json (family -> members and names) for
fix-up scripts. --all also lists families with one name that leave members unnamed.
"""
import json
import sys
from collections import defaultdict

from common import WORK, load_jar, read_rows, work_path


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if not args:
        sys.exit(__doc__)
    rev = args[0]
    mapping = work_path(args[1]) if len(args) > 1 else WORK / f"final-{rev}.tsv"
    show_all = "--all" in sys.argv
    jar = load_jar(rev)
    classes = {c["name"]: c for c in jar["classes"]}

    names = {}
    for r in read_rows(mapping):
        if r[0] == "method" and r[6] and r[6] != r[2]:
            names[(r[1], r[2], r[3])] = r[6]

    parent = {}

    def find(x):
        while parent.setdefault(x, x) != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x

    def union(a, b):
        parent[find(a)] = find(b)

    declared = defaultdict(set)
    for cn, c in classes.items():
        for m in c["methods"]:
            if m["static"] or m["name"] in ("<init>", "<clinit>") or m["access"] & 0x2:
                continue
            declared[cn].add((m["name"], m["desc"]))

    ancestors_cache = {}

    def ancestors(cn):
        if cn in ancestors_cache:
            return ancestors_cache[cn]
        out = []
        c = classes.get(cn)
        if c:
            for p in [c.get("super")] + list(c.get("interfaces") or []):
                if p in classes:
                    out.append(p)
                    out.extend(ancestors(p))
        ancestors_cache[cn] = out
        return out

    for cn in classes:
        for nd in declared[cn]:
            find((cn,) + nd)
            for a in ancestors(cn):
                if nd in declared[a]:
                    union((cn,) + nd, (a,) + nd)

    fams = defaultdict(list)
    for cn in classes:
        for nd in declared[cn]:
            fams[find((cn,) + nd)].append((cn,) + nd)

    out, conflicts = {}, 0
    for root, members in fams.items():
        if len(members) < 2:
            continue
        named = {m: names[m] for m in members if m in names}
        distinct = sorted(set(named.values()))
        if len(distinct) > 1 or (show_all and distinct and len(named) < len(members)):
            key = "|".join(root)
            out[key] = {"members": ["|".join(m) for m in sorted(members)],
                        "names": {"|".join(m): n for m, n in sorted(named.items())}}
            if len(distinct) > 1:
                conflicts += 1
                print(f"family {key}: {len(members)} members, names {distinct}")
                by = defaultdict(list)
                for m, n in named.items():
                    by[n].append(f"{m[0]}.{m[1]}")
                for n, ms in by.items():
                    print(f"    {n}: {', '.join(sorted(ms)[:12])}{' ...' if len(ms) > 12 else ''}")
    path = WORK / f"families-{rev}.json"
    json.dump(out, open(path, "w", encoding="utf8"), indent=1)
    print(f"{conflicts} families with conflicting names ({path})")


if __name__ == "__main__":
    main()
