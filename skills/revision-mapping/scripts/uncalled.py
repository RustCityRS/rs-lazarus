"""How much of a jar is the obfuscator's uncalled leftovers (what lazarus's dead-code pass drops).

usage: python uncalled.py REV [REV ...]

Counts obfuscated-name methods (1-3 letters) that no instruction invokes by name+descriptor,
split static/instance, and the classes holding most of them. 647 has ~16 (all Runnable.run,
natives or JNI callbacks); 742 has ~13,000, more than half its methods: each live method has an
uncalled original beside the copy that carries the dummy parameter.
"""
import sys
from collections import Counter

from common import load_jar

for rev in sys.argv[1:]:
    d = load_jar(rev)
    called = set()
    for c in d["classes"]:
        for m in c["methods"]:
            if m["body"]:
                for _, _, o, a in m["body"]["code"]:
                    if o.startswith("Invoke") and a:
                        called.add((a[1], a[2]))
    tot, unc, per = Counter(), Counter(), Counter()
    for c in d["classes"]:
        for m in c["methods"]:
            if m["name"].startswith("<") or len(m["name"]) > 3:
                continue
            kind = "static" if m["static"] else "instance"
            tot[kind] += 1
            if (m["name"], m["desc"]) not in called:
                unc[kind] += 1
                per[c["name"]] += 1
    print(f"{rev}: obfuscated methods {dict(tot)}; never called {dict(unc)}; most in {per.most_common(6)}")
