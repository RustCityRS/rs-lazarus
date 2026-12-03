"""Search the leaked-client symbol data stored in the skill (data/leaks/) for real Jagex names.

usage:
  python leaks.py PATTERN [--files NAME,NAME] [--max 60]   regex search (case-insensitive) in every file
  python leaks.py --members CLASS [--max 200]             methods of a C++ class (e.g. ClientScriptOpCode,
                                                          PlayerModel, jag::game::Camera)
  python leaks.py --list                                  the files and what they hold

Files are read in place (.gz transparently); nothing is downloaded. NAMES carry over to any
revision; IDS DO NOT: packet opcodes and CS2 command ids are scrambled in every client and every
revision, so the numbers in nxt-cs2names*.txt / nxt-*messages.txt never apply to your client.
Use those files only for spellings and for the set of names that exist.
"""
import gzip
import os
import re
import sys
from pathlib import Path

DATA = Path(__file__).resolve().parents[1] / "data" / "leaks"
ABOUT = {
    "osrs-symbols-table-demangled": "OSRS macOS client (osclient OS1669): every function symbol, demangled, by address (C++ namespaces jag::, jag::game::, jag::ui:: ...)",
    "osrs-symbols-table": "the same table, mangled (Itanium ABI)",
    "osrs-symbols": "the same symbols grouped by namespace/class (tree-ish)",
    "osrs-constants": "nm undefined/external symbols (system APIs the client links)",
    "osrs-strings": "string literals by section/address (log messages, asserts, file names)",
    "osrs-paths": "source and object paths of the build: the real library/folder layout (libs/game/runetek5/...)",
    "nxt-functions": "RS3 NXT client: function names (Class::Method(args)) of the whole C++ client",
    "nxt-cs2names": "an NXT client's CS2 command names, id: name (ids scrambled: names only!)",
    "nxt-cs2names-2": "another client's CS2 command names, id: name (ids scrambled: names only!)",
    "nxt-clientmessages": "client->server packet names, id: name (ids scrambled: names only!)",
    "nxt-servermessages": "server->client packet names, id: name (ids scrambled: names only!)",
}


def files(only=None):
    for p in sorted(DATA.glob("*.txt*")):
        stem = p.name.replace(".gz", "").replace(".txt", "")
        if only and stem not in only:
            continue
        yield stem, p


def lines(p):
    opener = gzip.open if p.suffix == ".gz" else open
    with opener(p, "rt", encoding="utf8", errors="replace") as fh:
        for line in fh:
            yield line.rstrip("\r\n")


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    limit = int(args[args.index("--max") + 1]) if "--max" in args else 60
    if args[0] == "--list":
        for stem, p in files():
            print(f"{p.name:40} {os.path.getsize(p) // 1024:>6} KB  {ABOUT.get(stem, '')}")
        return
    if args[0] == "--members":
        cls = args[1]
        pat = re.compile(r"(?:^|::|\s)" + re.escape(cls.split("::")[-1]) + r"::(~?[A-Za-z_][A-Za-z0-9_]*)\s*\(")
        seen = {}
        for stem in ("osrs-symbols-table-demangled", "nxt-functions"):
            for _, p in files({stem}):
                for line in lines(p):
                    if cls in line:
                        m = pat.search(line)
                        if m:
                            sig = line.split("\t")[-1].strip()
                            seen.setdefault(m.group(1), (stem, sig))
        for name, (stem, sig) in sorted(seen.items())[:limit]:
            print(f"{name:32} [{stem}] {sig[:160]}")
        print(f"({len(seen)} distinct members of {cls})")
        return
    only = set(args[args.index("--files") + 1].split(",")) if "--files" in args else None
    pat = re.compile(args[0], re.I)
    shown = 0
    for stem, p in files(only):
        seen = set()
        for line in lines(p):
            if pat.search(line):
                text = re.sub(r"^\s*0x[0-9a-fA-F]+\s+", "", line).strip()
                if text in seen:
                    continue
                seen.add(text)
                print(f"[{stem}] {text[:200]}")
                shown += 1
                if shown >= limit:
                    print(f"... (stopped at --max {limit})")
                    return


if __name__ == "__main__":
    main()
