"""Inspect a client jar together with its current mapping.

  python show.py REV class CLS                 fields and methods of an obfuscated class, with names
  python show.py REV method CLS MEMBER DESC    one method: params, locals (exact slot/start keys), bytecode
  python show.py REV find TEXT                 mapping rows whose name or key contains TEXT
  python show.py REV named NAME                classes whose mapped name ends with NAME
  python show.py REV callers CLS MEMBER DESC   methods that invoke this one

REV's mapping is its draft (WORK/merged-REV.tsv + WORK/frag/REV/*.tsv) if one exists, else
clients/REV/mapping.tsv. For a draft, `class` and `method` also print each member's counterparts
in the revisions it was matched from (WORK/d-REV-from-*.match.json), so you can open those too.
Quote descriptors on the command line: '(ILjava/lang/String;)V'.
"""
import glob
import json
import os
import re
import sys

from common import WORK, load_jar, mapping


def counterparts(rev):
    out = {}
    for p in glob.glob(str(WORK / f"d-{rev}-from-*.match.json")):
        src = re.search(r"-from-(.+)\.match\.json$", os.path.basename(p)).group(1)
        r = json.load(open(p, encoding="utf8"))
        for kind in ("classes", "fields", "methods"):
            for s, (t, score) in r[kind].items():
                out[(src, kind, t)] = (s, score)
    return out


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    rev, cmd, *args = sys.argv[1:]
    jar = load_jar(rev)
    classes = {c["name"]: c for c in jar["classes"]}
    rows = mapping(rev)
    cp = counterparts(rev)
    src_rows = {}

    def name_of(kind, *key):
        r = rows.get((kind,) + key + ("",) * (5 - len(key)))
        return r[6] if r else ""

    cname = lambda c: name_of("class", c) or "?"
    fname = lambda c, n, d: name_of("field", c, n, d)
    mname = lambda c, n, d: name_of("method", c, n, d)

    def resolve(kind, owner, name, desc):
        o = owner
        while o in classes:
            pool = classes[o]["fields"] if kind == "field" else classes[o]["methods"]
            if any(x["name"] == name and x["desc"] == desc for x in pool):
                return o
            o = classes[o]["super"]
        return None

    def cps(kind, key):
        found = []
        for (src, k, t), (s, score) in cp.items():
            if k == kind and t == key:
                if src not in src_rows:
                    src_rows[src] = mapping(src)
                sr = src_rows[src]
                if kind == "classes":
                    nm = sr.get(("class", s, "", "", "", ""), [""] * 8)[6]
                else:
                    a = s.split("|")
                    nm = sr.get(("field" if kind == "fields" else "method", a[0], a[1], a[2], "", ""), [""] * 8)[6]
                found.append(f"{src}: {s.replace('|', ' ')} = {nm or '?'} (score {score})")
        return "  [" + "; ".join(found) + "]" if found else ""

    if cmd == "named":
        for c in classes:
            if cname(c).endswith(args[0]):
                print(c, cname(c))
        return
    if cmd == "find":
        t = args[0].lower()
        for r in rows.values():
            if t in "\t".join(r).lower():
                print("\t".join(r))
        return
    if cmd == "callers":
        cn, mn, md = args
        for c in jar["classes"]:
            for m in c["methods"]:
                if m["body"] and any(o.startswith("Invoke") and a and a[1] == mn and a[2] == md and resolve("method", a[0], mn, md) == cn
                                     for _, _, o, a in m["body"]["code"]):
                    print(f"{c['name']} {m['name']} {m['desc']}  = {cname(c['name'])}.{mname(c['name'], m['name'], m['desc']) or '(unnamed)'}")
        return
    if cmd == "class":
        c = classes[args[0]]
        kind = "interface" if c["access"] & 0x200 else "abstract class" if c["access"] & 0x400 else "class"
        sup = c["super"]
        print(f"{kind} {c['name']} = {cname(c['name'])}  extends {sup} ({cname(sup) if sup in classes else 'external'})"
              f"  implements {c['interfaces']}" + cps("classes", c["name"]))
        print("fields:")
        for f in c["fields"]:
            key = f"{c['name']}|{f['name']}|{f['desc']}"
            print(f"  {'static ' if f['static'] else ''}{f['name']} {f['desc']} = {fname(c['name'], f['name'], f['desc']) or '(unnamed)'}" + cps("fields", key))
        print("methods:")
        for m in c["methods"]:
            key = f"{c['name']}|{m['name']}|{m['desc']}"
            n = len(m["body"]["code"]) if m["body"] else 0
            print(f"  {'static ' if m['static'] else ''}{m['name']} {m['desc']} = {mname(c['name'], m['name'], m['desc']) or '(unnamed)'}  [{n} insns]" + cps("methods", key))
        return
    if cmd == "method":
        cn, mn, md = args
        m = next(x for x in classes[cn]["methods"] if x["name"] == mn and x["desc"] == md)
        key = f"{cn}|{mn}|{md}"
        print(f"method {cn}.{mn}{md} = {mname(cn, mn, md) or '(unnamed)'}  in {cname(cn)}{'  static' if m['static'] else ''}" + cps("methods", key))
        first = 0 if m["static"] else 1
        print("params (slot type name):")
        ptypes = re.findall(r"\[*(?:L[^;]+;|[BCDFIJSZ])", md[1:md.index(")")])
        for s, t in zip(m["entry_slots"][first:], ptypes):
            r = rows.get(("param", cn, mn, md, str(s), ""))
            print(f"  {s} {t} {r[6] if r else '(unnamed)'}")
        names_at = {}
        print("locals (slot start name | defs uses):")
        for w in sorted(m["webs"], key=lambda w: (w["slot"], w["start"])):
            if w["entry"]:
                r = rows.get(("param", cn, mn, md, str(w["slot"]), "")) if w["slot"] or m["static"] else None
                label = r[6] if r else ("this" if w["slot"] == 0 and not m["static"] else "(param)")
            else:
                r = rows.get(("local", cn, mn, md, str(w["slot"]), str(w["start"])))
                label = r[6] if r else "(unnamed)"
                print(f"  {w['slot']} {w['start']} {label} | defs {w['defs']} uses {w['uses'][:12]}{'...' if len(w['uses']) > 12 else ''}")
            for pc in w["defs"] + w["uses"]:
                names_at[pc] = label
        if not m["body"]:
            print("(no code)")
            return
        print("code:")
        handlers = {h for _, _, h in m["body"]["handlers"]}
        for pc, ln, op, arg in m["body"]["code"]:
            note = ""
            if op in ("GetStatic", "PutStatic", "GetField", "PutField") and arg:
                o = resolve("field", *arg)
                txt = f"{arg[0]}.{arg[1]}:{arg[2]}"
                if o:
                    note = f"{cname(o)}.{fname(o, arg[1], arg[2]) or '(unnamed)'}"
            elif op.startswith("Invoke") and arg:
                o = resolve("method", *arg)
                txt = f"{arg[0]}.{arg[1]}{arg[2]}"
                if o:
                    note = f"{cname(o)}.{mname(o, arg[1], arg[2]) or '(unnamed)'}"
            elif op in ("New", "ANewArray", "CheckCast", "InstanceOf"):
                txt = arg
                if arg in classes:
                    note = cname(arg)
            elif op == "IInc":
                txt = f"{arg['index']} {arg['delta']:+d}"
                note = names_at.get(pc, "")
            elif (op.endswith("Load") or op.endswith("Store")) and isinstance(arg, int) or op == "Ret":
                txt = str(arg)
                note = names_at.get(pc, "")
            elif op == "Ldc":
                txt = json.dumps(list(arg.values())[0]) if isinstance(arg, dict) else str(arg)
            elif arg is None:
                txt = ""
            else:
                txt = json.dumps(arg)
            print(f"{'>' if pc in handlers else ' '}{pc:5} {op} {txt}" + (f"    ; {note}" if note else ""))
        return
    sys.exit(__doc__)


if __name__ == "__main__":
    main()
