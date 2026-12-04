"""Install a finished draft as the revision's mapping: copy WORK/final-REV.tsv (or the given file)
to clients/REV/mapping.tsv. Only after check.py passed on it (exit 0, 0 TypeScript errors).

usage: python promote.py REV [FILE]

Prints what it replaced. Regenerate out/ afterwards (the repo's CI script decompiles and
type-checks every client: python .github/scripts/clients.py decompile).
"""
import shutil
import sys

from common import WORK, client_dir, read_rows, work_path

if len(sys.argv) < 2:
    sys.exit(__doc__)
rev = sys.argv[1]
src = work_path(sys.argv[2]) if len(sys.argv) > 2 else WORK / f"final-{rev}.tsv"
dst = client_dir(rev) / "mapping.tsv"
old = len(read_rows(dst)) if dst.exists() else 0
shutil.copyfile(src, dst)
print(f"{dst}: {old} rows -> {len(read_rows(dst))} rows (from {src})")
