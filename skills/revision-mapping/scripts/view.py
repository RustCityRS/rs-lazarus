"""Write WORK/view-REV.tsv: REV's current mapping with a placeholder for everything unnamed, so the
decompiled TypeScript (python check.py REV WORK/view-REV.tsv --out WORK/viewREV) shows each one's
mapping key right in the code:

  F_<obf>          field            M_<obf>_<n>   method (n = its index in the class)
  P<slot>          parameter        L<slot>_<start>   local variable

usage: python view.py REV [REV ...]
Never-called methods (WORK/d-REV-from-*.match.json `t_dead_methods`) get no placeholders:
lazarus leaves them out.
"""
import glob
import json
import sys

from common import WORK, dead_methods, load_jar, mapping, write_rows

for rev in sys.argv[1:]:
    jar = load_jar(rev)
    rows = mapping(rev)
    dead = dead_methods(jar)
    for p in glob.glob(str(WORK / f"d-{rev}-from-*.match.json")):
        dead |= set(json.load(open(p, encoding="utf8")).get("t_dead_methods", []))
    add = []
    for c in jar["classes"]:
        cn = c["name"]
        if ("class", cn, "", "", "", "") not in rows:
            add.append(["class", cn, "", "", "", "", "Unknown_" + cn.replace("/", "_"), ""])
        for f in c["fields"]:
            if ("field", cn, f["name"], f["desc"], "", "") not in rows:
                add.append(["field", cn, f["name"], f["desc"], "", "", "F_" + f["name"], ""])
        for i, m in enumerate(c["methods"]):
            mk = (cn, m["name"], m["desc"])
            if "|".join(mk) in dead:
                continue
            if ("method",) + mk + ("", "") not in rows and m["name"] not in ("<init>", "<clinit>"):
                add.append(["method", cn, m["name"], m["desc"], "", "", f"M_{m['name']}_{i}", ""])
            if m["name"] in ("<init>", "<clinit>") and ("method",) + mk + ("", "") not in rows:
                # constructors need their own (identity) method row before params/locals can attach
                add.append(["method", cn, m["name"], m["desc"], "", "", m["name"], ""])
            for s in m["entry_slots"][(0 if m["static"] else 1):]:
                if ("param",) + mk + (str(s), "") not in rows:
                    add.append(["param", cn, m["name"], m["desc"], str(s), "", f"P{s}", ""])
            for w in m["webs"]:
                if not w["entry"] and ("local",) + mk + (str(w["slot"]), str(w["start"])) not in rows:
                    add.append(["local", cn, m["name"], m["desc"], str(w["slot"]), str(w["start"]), f"L{w['slot']}_{w['start']}", ""])
    write_rows(WORK / f"view-{rev}.tsv", list(rows.values()) + add)
    print(f"{rev}: {len(add)} placeholders -> {WORK / f'view-{rev}.tsv'}")
