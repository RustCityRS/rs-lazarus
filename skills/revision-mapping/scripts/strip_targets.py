"""Write a copy of a mapping with every static relocation removed (names kept, `Target/Class.`
prefixes dropped), to build a reference client whose statics initialise where the jar has them.

usage: python strip_targets.py MAPPING OUT.tsv

Decompile both (check.py REV MAPPING / check.py REV OUT.tsv --out check-REV-stripped, and lazarus's
own `--no-unscatter` for the reference build if the heuristic pass must stay off too) and compare
startup values of whatever clinit_deps.py flagged: the emitted initialisers, and for side effects
the client's state after boot (e.g. at the login screen). Force lazy `$clinit()`s before comparing.
Names may collide once statics share their original classes again: this is a reference build,
not a mapping to keep.
"""
import sys

from common import read_rows, work_path, write_rows

if len(sys.argv) < 3:
    sys.exit(__doc__)
rows = read_rows(work_path(sys.argv[1]))
n = 0
for r in rows:
    if r[0] in ("field", "method") and "." in r[6]:
        r[6] = r[6].rpartition(".")[2]
        n += 1
write_rows(work_path(sys.argv[2]), rows)
print(f"{n} relocations removed -> {work_path(sys.argv[2])}")
