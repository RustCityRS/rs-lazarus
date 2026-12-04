"""The methods lazarus's dead-code pass leaves out (crates/lazarus-ts/src/deadcode.rs, same rules).

A method with an obfuscated name (one to three letters) is dead when no call can reach it. A call
reaches the method its class or an ancestor declares and every override in a descendant (and the
ancestors of those: a subclass can implement an interface method with one it inherits). Calls made
only by dead methods do not count, so this repeats until nothing more goes. Kept regardless:
constructors and static initialisers, natives, every method of a class that declares natives (and
what those reach), names looked up reflectively (`Class.getMethod`/`getDeclaredMethod`), and
`jni` members of the mapping, if given.

Matching on name and descriptor alone, whatever the class, is not enough: with one- and
two-letter names, `a()V` is called somewhere in every jar, which keeps the obfuscator's uncalled
copies of every `a()V` alive.
"""
from collections import defaultdict

JDK_SHORT_NAMES = {"run", "get", "put", "add", "set", "end"}


def is_obfuscated_name(name):
    return 1 <= len(name) <= 3 and name.isascii() and name.isalpha() and name not in JDK_SHORT_NAMES


def _related(start, edges):
    seen, stack = set(), [start]
    while stack:
        c = stack.pop()
        if c in seen:
            continue
        seen.add(c)
        stack.extend(edges.get(c, ()))
    return seen


def uncalled_methods(classes, jni=()):
    """classes: jardump class dicts (a list, or a dict by name). Returns {(class, name, desc)}."""
    classes = list(classes.values()) if isinstance(classes, dict) else list(classes)
    parents = {c["name"]: ([c["super"]] if c.get("super") else []) + list(c.get("interfaces", ())) for c in classes}
    children = defaultdict(list)
    for c, ps in parents.items():
        for p in ps:
            children[p].append(c)
    ancestors = {c: _related(c, parents) for c in parents}
    family = {}
    for c in parents:
        f = set()
        for d in _related(c, children):
            f |= ancestors.get(d, {d})
        family[c] = f
    native = {c["name"] for c in classes if any(m["access"] & 0x100 for m in c["methods"])}
    reflected = set()
    for c in classes:
        for m in c["methods"]:
            code = m["body"]["code"] if m.get("body") else []
            if any(op == "InvokeVirtual" and a and a[0] == "java/lang/Class" and a[1] in ("getDeclaredMethod", "getMethod")
                   for _, _, op, a in code):
                reflected |= {a["s"] for _, _, op, a in code
                              if op == "Ldc" and isinstance(a, dict) and "s" in a and len(a["s"]) > 2}
    jni = set(jni)
    live = {c["name"]: {(m["name"], m["desc"]) for m in c["methods"]} for c in classes}
    is_native = {(c["name"], m["name"], m["desc"]) for c in classes for m in c["methods"] if m["access"] & 0x100}
    dead = set()
    while True:
        declared = {(c, n, d) for c, ms in live.items() for n, d in ms}

        def reach(owner, name, desc, out):
            for c in family.get(owner, ()):
                if (c, name, desc) in declared:
                    out.add((c, name, desc))

        called = set()
        for c in classes:
            cn = c["name"]
            if cn in native:
                for n, d in live[cn]:
                    reach(cn, n, d, called)
            for m in c["methods"]:
                if (m["name"], m["desc"]) not in live[cn] or not m.get("body"):
                    continue
                for _, _, op, a in m["body"]["code"]:
                    if op.startswith("Invoke") and a and len(a) >= 3:
                        reach(a[0], a[1], a[2], called)
        queue = [k for k in declared if k[0] in native or not is_obfuscated_name(k[1]) or k[1] in reflected or k in jni]
        queue += list(called)
        spread = set()
        while queue:
            k = queue.pop()
            if k in spread:
                continue
            spread.add(k)
            got = set()
            reach(*k, got)
            for x in got - called:
                called.add(x)
                queue.append(x)
        removed = {k for k in declared
                   if k[0] not in native and k[1] not in ("<init>", "<clinit>") and k not in is_native
                   and is_obfuscated_name(k[1]) and k[1] not in reflected and k not in jni and k not in called}
        if not removed:
            return dead
        for c, n, d in removed:
            live[c].discard((n, d))
        dead |= removed
