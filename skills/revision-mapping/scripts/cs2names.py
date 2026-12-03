"""Name a revision's CS2 command machinery from a command table (`<id>=<name>` per line, e.g.
rs-majula/content/<rev>/pack/cs2_command.pack).

usage: python cs2names.py REV PACK OUT.tsv --handler-target CLASSPATH --command-class CLASSPATH
  e.g. (runetek5 layout) --handler-target jagex5/game/script/ScriptRunner
                         --command-class jagex5/game/script/ClientScriptCommand
  Pick paths that follow the revision's layout (references/format-and-conventions.md).

Finds the live dispatcher by itself: a called method with a large tableswitch on an int field of
its command parameter (`cmd.id * multiplier`) whose cases each call one static handler taking the
script state. Then:
  - the command class: --command-class, each static instance its UPPER_SNAKE command name (from
    `new Cmd(id, ...)` in <clinit>; the id's multiplier is checked to cancel: stored * mult == 1);
  - each live handler: the command's name verbatim (snake_case; core instructions keep the table's
    PascalCase), relocated to --handler-target (every named static gets a target, as in 647+).
Handlers sharing a name get _2, _3. Dead copies of handlers are not named: lazarus drops them.
"""
import sys
from collections import Counter

from common import load_jar, work_path, write_rows

args = sys.argv[1:]
if len(args) < 3:
    sys.exit(__doc__)
rev, pack, out_path = args[0], args[1], work_path(args[2])
if "--handler-target" not in args or "--command-class" not in args:
    sys.exit(__doc__)
target = args[args.index("--handler-target") + 1]
cmd_class_name = args[args.index("--command-class") + 1]

names = {}
for line in open(pack, encoding="utf8"):
    if "=" in line:
        i, n = line.strip().split("=", 1)
        names[int(i)] = n
jar = load_jar(rev)
cls = {c["name"]: c for c in jar["classes"]}
called = set()
for c in jar["classes"]:
    for m in c["methods"]:
        if m["body"]:
            for _, _, o, a in m["body"]["code"]:
                if o.startswith("Invoke") and a:
                    called.add((a[0], a[1], a[2]))


def i32(x):
    x &= 0xFFFFFFFF
    return x - (1 << 32) if x >= 1 << 31 else x


best = None
for c in jar["classes"]:
    for m in c["methods"]:
        if not m["body"] or (c["name"], m["name"], m["desc"]) not in called:
            continue
        code = m["body"]["code"]
        for k, ins in enumerate(code):
            if ins[2] != "TableSwitch" or len(ins[3]["targets"]) < 200:
                continue
            head = code[max(0, k - 5):k]
            gf = next((h for h in head if h[2] == "GetField"), None)
            if not gf:
                continue
            mult = next((h[3]["i"] for h in head if h[2] == "Ldc" and isinstance(h[3], dict) and "i" in h[3]), 1)
            by_pc = {x[0]: j for j, x in enumerate(code)}
            handlers = {}
            for case, t in zip(range(ins[3]["low"], ins[3]["high"] + 1), ins[3]["targets"]):
                for x in code[by_pc[t]:by_pc[t] + 6]:
                    if x[2] == "InvokeStatic":
                        handlers[case] = tuple(x[3]); break
                    if x[2] in ("Return", "Goto", "AThrow"):
                        break
            score = len(handlers)
            if score > len(ins[3]["targets"]) * 0.8 and (best is None or score > best[0]):
                best = (score, c["name"], m["name"], m["desc"], gf[3], mult, handlers)
if best is None:
    sys.exit("no dispatcher found (a called method with a big tableswitch whose cases call static handlers)")
_, d_owner, d_name, d_desc, (cmd_cls, id_field, _), mult, handler_of = best
print(f"dispatcher {d_owner}.{d_name}{d_desc}: switch on {cmd_cls}.{id_field} * {mult}, {len(handler_of)} handler cases")

# the command constants: new Cmd(id, ...) -> PutStatic Cmd.field
if mult != 1:
    ctor_ok = False
    for m in cls[cmd_cls]["methods"]:
        if m["name"] == "<init>" and m["body"]:
            cc = m["body"]["code"]
            for k, ins in enumerate(cc):
                if ins[2] == "PutField" and ins[3][1] == id_field:
                    ks = [w[3]["i"] for w in cc[max(0, k - 4):k] if w[2] == "Ldc" and isinstance(w[3], dict) and "i" in w[3]]
                    if ks and i32(ks[-1] * mult) == 1:
                        ctor_ok = True
    if not ctor_ok:
        sys.exit(f"the id multiplier {mult} does not cancel in {cmd_cls}.<init>: ids would be wrong")
clinit = next(m for m in cls[cmd_cls]["methods"] if m["name"] == "<clinit>")["body"]["code"]
field_of, pending = {}, None
for k, ins in enumerate(clinit):
    if ins[2] == "New" and ins[3] == cmd_cls and k + 2 < len(clinit):
        nxt = clinit[k + 2]
        pending = nxt[3] if nxt[2] in ("Sipush", "Bipush", "IConst") else nxt[3].get("i") if nxt[2] == "Ldc" and isinstance(nxt[3], dict) else None
    if ins[2] == "PutStatic" and ins[3][0] == cmd_cls and ins[3][2] == f"L{cmd_cls};" and pending is not None:
        field_of[pending] = ins[3][1]
        pending = None

rows = [["class", cmd_cls, "", "", "", "", cmd_class_name, "CS2 command: its id indexes the dispatcher and the command table"]]
rows.append(["field", cmd_cls, id_field, "I", "", "", "id", "the command's id"])
for cid, fname in sorted(field_of.items()):
    if cid in names:
        rows.append(["field", cmd_cls, fname, f"L{cmd_cls};", "", "", names[cid].upper(), ""])
seen = Counter()
for cid, (o, n, ds) in sorted(handler_of.items()):
    if cid not in names:
        continue
    nm = names[cid]
    seen[nm] += 1
    rows.append(["method", o, n, ds, "", "", f"{target}.{nm}{'' if seen[nm] == 1 else '_' + str(seen[nm])}", f"CS2 command {cid}"])
write_rows(out_path, rows)
print(f"{len(names)} commands in the table; {sum(r[0] == 'field' for r in rows) - 1} constants and "
      f"{sum(r[0] == 'method' for r in rows)} handlers named -> {out_path}")
