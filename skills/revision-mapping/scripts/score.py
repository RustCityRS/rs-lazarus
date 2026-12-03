import sys
import os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import work_path
from collections import Counter
def load(p):
    d = {}
    for line in open(work_path(p), encoding="utf8").read().splitlines()[1:]:
        c = (line.split("\t") + [""] * 8)[:8]
        if c[0] == "applet": continue
        d[tuple(c[:6])] = c[6]
    return d
got, want = load(sys.argv[1]), load(sys.argv[2])
st = Counter()
wrong = []
for k, v in want.items():
    if k not in got: st[k[0], "missing"] += 1
    elif got[k] == v: st[k[0], "ok"] += 1
    else:
        st[k[0], "differs"] += 1; wrong.append((k, got[k], v))
for k in got:
    if k not in want: st[k[0], "extra"] += 1
for kind in ("class", "field", "method", "param", "local"):
    print(kind, {s: st[kind, s] for s in ("ok", "differs", "missing", "extra")})
if len(sys.argv) > 3:
    for k, g, w in wrong[: int(sys.argv[3])]: print("  ", "|".join(k), "got", g, "want", w)
