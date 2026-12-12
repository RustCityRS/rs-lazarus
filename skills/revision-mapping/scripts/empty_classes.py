"""List generated classes with an empty body, and those no other generated file uses (which the
decompiler's cleanup should have left out: a decompiler bug, not a mapping one).

usage: python empty_classes.py OUT_DIR [OUT_DIR ...]     e.g. out/647
"""
import os
import re
import sys

for root in sys.argv[1:]:
    src = os.path.join(root, "src")
    files = {}
    for d, dirs, fs in os.walk(src):
        dirs[:] = [x for x in dirs if not (d == src and x == "std")]
        for f in fs:
            # the WasmGC build's glue (src/wasm-*.ts) lists every class: not a use
            if f.endswith(".ts") and not (d == src and f.startswith("wasm-")):
                p = os.path.join(d, f)
                files[p] = open(p, encoding="utf8").read()
    empty = []
    for p, t in files.items():
        if os.path.basename(p).startswith("$"):
            continue
        code = [l.strip() for l in t.splitlines() if l.strip() and not l.strip().startswith("//")]
        if len(code) == 2 and code[0].startswith("export class") and code[1] == "}":
            empty.append((p, re.match(r"export class (\w+)", code[0]).group(1)))
    unused = [n for p, n in empty if not any(
        q != p and not os.path.basename(q).startswith("$") and re.search(r"\b" + re.escape(n) + r"\b", t)
        for q, t in files.items())]
    print(f"{root}: empty classes {len(empty)}; empty and unused {unused}")
