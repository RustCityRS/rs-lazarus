"""Cross-revision consistency: carry revision A's (final) names into revision B with the matcher and
list where B's names disagree, grouped into worker tasks.

usage: python consistency.py A B [--a-mapping PATH] [--b-mapping PATH] [--cap 45] [--pins PINS.tsv]

A's mapping defaults to WORK/final-A.tsv if present, else clients/A/mapping.tsv; B's likewise.
Writes WORK/c-A-B.tsv (+ .match.json), prints agreement per kind, and writes
WORK/cons/cNN.md tasks (one per class group). Each disagreement is one of:
  (a) the matcher paired two different members (twins: X/Z, offsets/lengths, player/npc), both
      names right: no change;  (b) one side is wrong: fix it;  (c) both wrong.
--pins (matcher.py's format) fixes the class pairs, e.g. built from B's final class names where
the two revisions' matcher pairs are unreliable. Only the code decides; prefer the established revision's name when both fit. Never "fix" a
hand-made reference mapping silently: report its errors.
"""
import json
import re
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

from common import WORK, client_dir, jar_json, read_tsv, work_path

args = sys.argv[1:]
if len(args) < 2:
    sys.exit(__doc__)
a, b = args[0], args[1]
cap = int(args[args.index("--cap") + 1]) if "--cap" in args else 45


def default_mapping(rev):
    f = WORK / f"final-{rev}.tsv"
    return f if f.exists() else client_dir(rev) / "mapping.tsv"


am = work_path(args[args.index("--a-mapping") + 1]) if "--a-mapping" in args else default_mapping(a)
bm = work_path(args[args.index("--b-mapping") + 1]) if "--b-mapping" in args else default_mapping(b)
pre = WORK / f"c-{a}-{b}"
pins = ["--pins", str(work_path(args[args.index("--pins") + 1]))] if "--pins" in args else []
subprocess.run([sys.executable, str(Path(__file__).with_name("matcher.py")), str(jar_json(a)), str(am), str(jar_json(b)), str(pre), *pins], check=True)
JUNK = re.compile(r"^field\d+$")
got = {k: v[6] for k, v in read_tsv(str(pre) + ".tsv").items() if k[0] != "applet"}
want = {k: v[6] for k, v in read_tsv(bm).items() if k[0] != "applet"}
m = json.load(open(str(pre) + ".match.json", encoding="utf8"))
inv = {t: s for kind in ("fields", "methods") for s, (t, sc) in m[kind].items()}
cls_b = {k[1]: v for k, v in want.items() if k[0] == "class"}
st, groups = Counter(), defaultdict(list)
for k, v in got.items():
    if k not in want:
        continue
    if want[k] == v:
        st[k[0], "same"] += 1
    elif JUNK.match(v) and JUNK.match(want[k]):
        st[k[0], "junk"] += 1
    else:
        st[k[0], "differ"] += 1
        sk = inv.get("|".join(k[1:4]), "?")
        groups[cls_b.get(k[1], k[1])].append(
            f"- {a}->{b}: {k[0]} in {b} `{'|'.join(k[1:6])}` is {want[k]!r}; its counterpart in {a} (`{sk}`) is {v!r}")
for kind in ("class", "field", "method", "param", "local"):
    print(f"  {kind}: " + ", ".join(f"{s} {st[kind, s]}" for s in ("same", "junk", "differ")))
bins = []
for owner, its in sorted(groups.items(), key=lambda x: -len(x[1])):
    for i in range(0, len(its), cap):
        chunk = its[i:i + cap]
        for bn in bins:
            if bn[0] + len(chunk) <= cap:
                bn[0] += len(chunk); bn[1].append((owner, chunk)); break
        else:
            bins.append([len(chunk), [(owner, chunk)]])
(WORK / "cons").mkdir(exist_ok=True)
for n, (size, parts) in enumerate(bins, 1):
    text = [f"# Consistency task {a}->{b} c{n:02d}: {size} disagreements"]
    for owner, chunk in parts:
        text += ["", f"### {owner}"] + chunk
    (WORK / "cons" / f"{a}-{b}-c{n:02d}.md").write_text("\n".join(text) + "\n", encoding="utf8")
print(f"{len(bins)} consistency tasks in {WORK / 'cons'}")
