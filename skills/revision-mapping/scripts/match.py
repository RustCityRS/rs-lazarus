"""Carry a mapped revision's names to another revision (bytecode matcher, see matcher.py).

usage: python match.py SOURCE TARGET [--source-mapping PATH] [--out PREFIX] [--pins PINS.tsv]

Reads WORK/jar-SOURCE.json, WORK/jar-TARGET.json (python dump.py ...) and SOURCE's mapping
(clients/SOURCE/mapping.tsv, or a draft's final-SOURCE.tsv with --source-mapping). Writes
WORK/d-TARGET-from-SOURCE.tsv (rows keyed for TARGET) and .match.json (the class, field and method
pairs with scores, what stayed unmatched, and TARGET's never-called methods).
--pins settles class pairs the scores get wrong (format: matcher.py's docstring), e.g. when the
two jars come from different obfuscator generations.
A match of two revisions far apart takes minutes (647 -> 742: ~10 min); run it in the background.
"""
import subprocess
import sys
from pathlib import Path

from common import WORK, client_dir, jar_json, work_path

args = sys.argv[1:]
if len(args) < 2:
    sys.exit(__doc__)
src, tgt = args[0], args[1]
smap = client_dir(src) / "mapping.tsv"
out = WORK / f"d-{tgt}-from-{src}"
if "--source-mapping" in args:
    smap = work_path(args[args.index("--source-mapping") + 1])
if "--out" in args:
    out = work_path(args[args.index("--out") + 1])
extra = ["--pins", str(work_path(args[args.index("--pins") + 1]))] if "--pins" in args else []
subprocess.run([sys.executable, str(Path(__file__).with_name("matcher.py")), str(jar_json(src)), str(smap),
                str(jar_json(tgt)), str(out), *extra], check=True)
