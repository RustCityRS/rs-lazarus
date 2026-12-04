"""Shared paths and file helpers for the revision-mapping scripts.

REPO: the rs-lazarus checkout (env REPO, else found from this file: skills/revision-mapping/scripts).
WORK: where dumps, drafts, fragments and reports live (env WORK, else <REPO>/target/mapping-work,
      which git already ignores). Every script reads and writes there unless told otherwise.
"""
import glob
import json
import os
import sys
from pathlib import Path

from deadcode import uncalled_methods

REPO = Path(os.environ.get("REPO") or Path(__file__).resolve().parents[3])
WORK = Path(os.environ.get("WORK") or REPO / "target" / "mapping-work")
CLIENTS = REPO / "clients"  # one folder per client, by game: clients/rs2/225, clients/rs2/beta/186
HEADER = "kind\tclass\tmember\tdesc\tslot\tstart\tname\tcomment"
WORK.mkdir(parents=True, exist_ok=True)

# optional reference checkouts (see references/sources.md); env overrides, else siblings of REPO
RESOURCES = {
    "OSCLIENT_NXT": Path(os.environ.get("OSCLIENT_NXT") or REPO.parent / "osclient-nxt"),
    "RS_MAJULA": Path(os.environ.get("RS_MAJULA") or REPO.parent / "rs-majula"),
    "CLIENT_TS": Path(os.environ.get("CLIENT_TS") or REPO.parent / "client-ts"),
}


def client_dir(rev):
    """The folder of a revision's client.jar and mapping.tsv, at any depth below clients/:
    clients/<game>/<rev> (rs2, osrs, rs3), a beta in clients/<game>/beta/<rev>, or clients/<rev>.
    A revision with no folder yet gets clients/rs2/<rev>."""
    found = sorted({jar.parent for jar in CLIENTS.rglob("client.jar") if jar.parent.name == rev})
    if len(found) > 1:
        sys.exit(f"revision {rev} is in more than one client folder: {', '.join(map(str, found))}")
    return found[0] if found else CLIENTS / "rs2" / rev


def client_revs():
    """Every revision with a client folder, by name."""
    return sorted(p.parent.name for p in CLIENTS.rglob("client.jar"))


def work_path(p):
    """A path argument: as given if it exists or is absolute, else relative to WORK. Lets every
    command name work files plainly (`merged-274.tsv`) on any OS and shell."""
    path = Path(p)
    if path.is_absolute() or path.exists():
        return path
    return WORK / path


def jar_json(rev):
    """WORK/jar-<rev>.json, the jardump output (see tools/jardump)."""
    p = WORK / f"jar-{rev}.json"
    if not p.exists():
        sys.exit(f"{p} is missing: run  python dump.py {rev}")
    return p


def load_jar(rev):
    return json.load(open(jar_json(rev), encoding="utf8"))


def is_bundled_library(name):
    """Third-party packages whose original class and member names are present in the jar."""
    return name.startswith(("org/bouncycastle/", "org/json/"))


def view_class_name(obfuscated_name):
    return "Unknown_" + obfuscated_name.replace("/", "_")


def read_rows(path):
    """Rows of a mapping TSV as 8-cell lists (header skipped)."""
    out = []
    for line in open(path, encoding="utf8").read().splitlines()[1:]:
        if line.strip():
            out.append((line.split("\t") + [""] * 8)[:8])
    return out


def row_key(c):
    return ("applet", c[6].split("=")[0]) if c[0] == "applet" else tuple(c[:6])


def read_tsv(path):
    return {row_key(c): c for c in read_rows(path)}


def write_rows(path, rows):
    order = {"class": 0, "field": 1, "method": 2, "param": 3, "local": 4, "jni": 5, "sync": 6, "maybe_async": 6, "applet": 7}

    def sk(r):
        if r[0] == "applet":
            return (1, "", 0, "", "", 0, 0, 0)
        member_sort = r[2] if r[0] == "field" else ""
        method_sort = r[2] + r[3] if r[0] in ("method", "param", "local", "jni", "sync", "maybe_async") else ""
        return (0, r[1], 0 if r[0] == "class" else 1 if r[0] == "field" else 2, member_sort, method_sort,
                order.get(r[0], 9), int(r[4] or 0), int(r[5] or 0))

    with open(path, "w", encoding="utf8", newline="\n") as fh:
        fh.write(HEADER + "\n")
        for r in sorted(rows, key=sk):
            fh.write("\t".join(r) + "\n")


def is_draft(rev):
    return (WORK / f"merged-{rev}.tsv").exists()


def mapping(rev):
    """The current mapping of a revision: a draft (WORK/merged-<rev>.tsv with every
    WORK/frag/<rev>/*.tsv on top, zz* files last) if one exists, else its client folder's mapping.tsv."""
    if not is_draft(rev):
        return read_tsv(client_dir(rev) / "mapping.tsv")
    rows = read_tsv(WORK / f"merged-{rev}.tsv")
    for f in sorted(glob.glob(str(WORK / "frag" / rev / "*.tsv")),
                    key=lambda p: (os.path.basename(p).startswith("zz"), os.path.basename(p))):
        rows.update(read_tsv(f))
    return rows


REAL_SHORT = {"run", "get", "put", "add", "set", "end", "out", "err"}


def is_obf(name):
    """An obfuscator-given name: 1-3 letters (647+ use three), minus a few real short names."""
    return len(name) <= 2 or (len(name) == 3 and name.isalpha() and name not in REAL_SHORT)


def dead_methods(jar, jni=()):
    """'cls|name|desc' of the methods lazarus's dead-code pass leaves out (deadcode.py: the same rules
    as crates/lazarus-ts/src/deadcode.rs, calls resolved through the class hierarchy). Pass the
    mapping's `jni` keys (class, member, desc) to keep those, as lazarus does."""
    return {"|".join(k) for k in uncalled_methods(jar["classes"], jni)}


def unused_statics(jar, dead=None):
    """'cls|name|desc' of static fields no live method reads or writes. lazarus does not emit
    them, so they need no name (OSRS 1: 517 of its 2,800 fields)."""
    if dead is None:
        dead = dead_methods(jar)
    cls = {c["name"]: c for c in jar["classes"]}
    declared = {(c["name"], f["name"], f["desc"]): f["static"] for c in jar["classes"] for f in c["fields"]}

    def resolve(owner, name, desc):
        while owner in cls:
            if (owner, name, desc) in declared:
                return owner, name, desc
            owner = cls[owner]["super"]
        return None

    used = set()
    for c in jar["classes"]:
        for m in c["methods"]:
            if f"{c['name']}|{m['name']}|{m['desc']}" in dead or not m["body"]:
                continue
            for _, _, op, a in m["body"]["code"]:
                if op in ("GetField", "GetStatic", "PutField", "PutStatic") and a:
                    k = resolve(*a)
                    if k:
                        used.add(k)
    return {"|".join(k) for k, static in declared.items() if static and k not in used}


def lazarus_exe():
    exe = REPO / "target" / "release" / ("lazarus.exe" if os.name == "nt" else "lazarus")
    if not exe.exists():
        sys.exit(f"{exe} is missing: run  cargo build --release  in {REPO}")
    return exe
