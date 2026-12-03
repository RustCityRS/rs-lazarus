"""Move classes to other packages in a mapping: class rows and the `path/Class.` target prefix of
relocated statics (a target can be a class that exists only as a relocation target).

usage: python restructure.py MAPPING [--move OLD=NEW ...] [--prefix OLD/=NEW/ ...] [--write]

  --move   one class path: jagex5/ui/Option=jagex5/game/clientoptions/Option
  --prefix every path under a package: rs2lib/=jagex3/
Dry run by default (prints what would move); --write rewrites MAPPING. Refuses when two classes
would end up at the same path (compared case-insensitively, as on case-insensitive file
systems). Regenerate out/ afterwards.
Layout conventions per era are in references/format-and-conventions.md.
"""
import sys
from collections import Counter, defaultdict
from pathlib import Path


def rewrite(path, fn, write):
    raw = Path(path).read_text(encoding="utf8")
    nl = "\r\n" if "\r\n" in raw else "\n"
    lines = raw.split(nl)
    moved, seen, out = Counter(), defaultdict(list), []
    for i, line in enumerate(lines):
        c = line.split("\t")
        if i > 0 and len(c) >= 7:
            if c[0] == "class":
                new = fn(c[6])
                if new != c[6]:
                    moved[(c[6], new)] += 1
                    c[6] = new
                seen[new.lower()].append(c[1])
            elif c[0] in ("field", "method") and "." in c[6]:
                t, _, member = c[6].rpartition(".")
                new = fn(t)
                if new != t:
                    moved[(t, new)] += 1
                    c[6] = new + "." + member
        out.append("\t".join(c))
    clashes = {k: v for k, v in seen.items() if len(v) > 1}
    if write and not clashes:
        Path(path).write_text(nl.join(out), encoding="utf8")
    return moved, clashes


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    moves, prefixes = {}, []
    for i, a in enumerate(args):
        if a == "--move":
            o, n = args[i + 1].split("=", 1); moves[o] = n
        if a == "--prefix":
            o, n = args[i + 1].split("=", 1); prefixes.append((o, n))

    def fn(p):
        if p in moves:
            return moves[p]
        for o, n in prefixes:
            if p.startswith(o):
                return n + p[len(o):]
        return p

    moved, clashes = rewrite(args[0], fn, "--write" in args)
    for (o, n), rows in sorted(moved.items()):
        print(f"  {o} -> {n}  ({rows} rows)")
    print(f"{len({o for o, n in moved})} class paths, {sum(moved.values())} rows; clashes: {clashes or 'none'}"
          + ("" if "--write" in args else "  (dry run: add --write)"))


if __name__ == "__main__":
    main()
