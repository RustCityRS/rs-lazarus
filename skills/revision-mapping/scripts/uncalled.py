"""How much of a jar is the obfuscator's uncalled leftovers (what lazarus's dead-code pass drops).

usage: python uncalled.py REV [REV ...]

Counts obfuscated-name methods (1-3 letters) that no call reaches (deadcode.py: lazarus's rules),
split static/instance, and the classes holding most of them. 647 has none; 742 has ~13,600, more
than half its methods: each live method has an uncalled original beside the copy that carries the
dummy parameter. OSRS 1 has ~2,300 (copies of methods, several per original).
"""
import sys
from collections import Counter

from common import load_jar
from deadcode import is_obfuscated_name, uncalled_methods

for rev in sys.argv[1:]:
    d = load_jar(rev)
    dead = uncalled_methods(d["classes"])
    tot, unc, per = Counter(), Counter(), Counter()
    for c in d["classes"]:
        for m in c["methods"]:
            if m["name"].startswith("<") or not is_obfuscated_name(m["name"]):
                continue
            kind = "static" if m["static"] else "instance"
            tot[kind] += 1
            if (c["name"], m["name"], m["desc"]) in dead:
                unc[kind] += 1
                per[c["name"]] += 1
    print(f"{rev}: obfuscated methods {dict(tot)}; never called {dict(unc)}; most in {per.most_common(6)}")
