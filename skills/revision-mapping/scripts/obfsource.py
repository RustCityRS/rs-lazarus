"""Turn a deobfuscated Java source tree that keeps `@ObfuscatedName("...")` annotations into a
mapping TSV for the original obfuscated jar, so match.py can carry its names to other revisions.

usage: python obfsource.py SRC_DIR JAR_JSON OUT_TSV [--keep-placeholders]

  SRC_DIR     the source root (searched recursively for *.java)
  JAR_JSON    WORK/jar-<rev>.json of the ORIGINAL obfuscated jar (python dump.py, or jardump JAR)
  OUT_TSV     the mapping to write (class, field, method rows keyed for that jar)

Annotation forms handled: class "pa", field "pa.e", method "pa.e(I)I". Class rows get the package
path of the source file plus the class name. Names that are placeholders (field123, method456,
class789, arg0, ...) are skipped unless --keep-placeholders: they carry no information. Field
descriptors come from the jar (the annotation has none). Annotated members whose obfuscated key is
not in the jar are counted and skipped.
"""
import json
import re
import sys
from pathlib import Path

from common import HEADER, work_path

PLACEHOLDER = re.compile(r"^(field|method|class|arg|var|local|param|unnamed|Class)_?\d+$")
ANNOT = re.compile(r'@ObfuscatedName\("([^"]+)"\)')
CLASS_DECL = re.compile(r"\b(?:class|interface|enum|@interface|record)\s+(\w+)")
MEMBER_DECL = re.compile(r"^\s*(?:@\w+(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|static|final|abstract|synchronized|native|transient|volatile|default|strictfp)\s+)*(?:<[^>]+>\s+)?([\w.<>\[\],? ]+?)\s+(\w+)\s*(\(|=|;|,)")


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) < 3:
        sys.exit(__doc__)
    src, jar_json, out = Path(args[0]), work_path(args[1]), work_path(args[2])
    keep = "--keep-placeholders" in sys.argv
    jar = json.load(open(jar_json, encoding="utf8"))
    classes = {c["name"]: c for c in jar["classes"]}
    fields = {(c["name"], f["name"]): f["desc"] for c in jar["classes"] for f in c["fields"]}
    methods = {(c["name"], m["name"], m["desc"]) for c in jar["classes"] for m in c["methods"]}

    rows, stats = [], dict(classes=0, fields=0, methods=0, placeholder=0, missing=0)
    for path in sorted(src.rglob("*.java")):
        text = path.read_text(encoding="utf8", errors="replace")
        pkg = re.search(r"^\s*package\s+([\w.]+)\s*;", text, re.M)
        pkgpath = pkg.group(1).replace(".", "/") + "/" if pkg else ""
        lines = text.split("\n")
        i = 0
        owner = None  # obfuscated name of the outermost annotated class in this file
        while i < len(lines):
            m = ANNOT.search(lines[i])
            if not m:
                i += 1
                continue
            key = m.group(1)
            # the declaration is on the same line after the annotation, or on the next code line
            rest = lines[i][m.end():].strip()
            j = i
            while not rest or rest.startswith("@"):
                j += 1
                if j >= len(lines):
                    break
                rest = lines[j].strip()
            i = j + 1
            if "." not in key and "(" not in key:  # a class
                d = CLASS_DECL.search(rest)
                if not d:
                    continue
                name = d.group(1)
                if key not in classes:
                    stats["missing"] += 1
                    continue
                owner = key
                if not keep and PLACEHOLDER.match(name):
                    stats["placeholder"] += 1
                    continue
                rows.append(["class", key, "", "", "", "", pkgpath + name, ""])
                stats["classes"] += 1
                continue
            d = MEMBER_DECL.match(rest)
            if not d:
                continue
            name = d.group(2)
            cls, _, member = key.partition(".")
            if "(" in member:  # method "e(I)I"
                mname, _, desc = member.partition("(")
                desc = "(" + desc
                if (cls, mname, desc) not in methods:
                    stats["missing"] += 1
                    continue
                if not keep and PLACEHOLDER.match(name):
                    stats["placeholder"] += 1
                    continue
                rows.append(["method", cls, mname, desc, "", "", name, ""])
                stats["methods"] += 1
            else:
                desc = fields.get((cls, member))
                if desc is None:
                    stats["missing"] += 1
                    continue
                if not keep and PLACEHOLDER.match(name):
                    stats["placeholder"] += 1
                    continue
                rows.append(["field", cls, member, desc, "", "", name, ""])
                stats["fields"] += 1

    # a member row needs its class row: add the obfuscated class name where it was unnamed
    have = {r[1] for r in rows if r[0] == "class"}
    for r in list(rows):
        if r[0] != "class" and r[1] not in have:
            rows.append(["class", r[1], "", "", "", "", r[1], ""])
            have.add(r[1])
    order = {"class": 0, "field": 1, "method": 2}
    rows.sort(key=lambda r: (r[1], order[r[0]], r[2], r[3]))
    with open(out, "w", encoding="utf8", newline="\n") as fh:
        fh.write(HEADER + "\n")
        for r in rows:
            fh.write("\t".join(r) + "\n")
    print(f"{out}: {stats['classes']} classes, {stats['fields']} fields, {stats['methods']} methods "
          f"(skipped {stats['placeholder']} placeholder names, {stats['missing']} keys not in the jar)")


if __name__ == "__main__":
    main()
