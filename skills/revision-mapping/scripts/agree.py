import sys
import os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import work_path
import re
from collections import Counter
JUNK = re.compile(r"^field\d+$")
def load(p):
    d = {}
    for line in open(work_path(p), encoding="utf8").read().splitlines()[1:]:
        c = (line.split("\t") + [""] * 8)[:8]
        if c[0] != "applet": d[tuple(c[:6])] = c[6]
    return d
got, want = load(sys.argv[1]), load(sys.argv[2])
st, diffs = Counter(), []
for k, v in got.items():
    if k not in want: continue
    if want[k] == v: st[k[0], "same"] += 1
    elif JUNK.match(v) and JUNK.match(want[k]): st[k[0], "junk"] += 1
    else: st[k[0], "differ"] += 1; diffs.append((k, v, want[k]))
for kind in ("class", "field", "method", "param", "local"):
    print(" ", kind, {s: st[kind, s] for s in ("same", "junk", "differ")})
for k, a, b in diffs[: int(sys.argv[3]) if len(sys.argv) > 3 else 0]:
    print("   ", "|".join(k), "carried:", a, " final:", b)
