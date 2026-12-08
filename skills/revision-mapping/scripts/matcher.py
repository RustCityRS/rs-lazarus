"""Cross-revision matcher: carries a mapping from a named jar (S) to another revision's jar (T).

usage: python matcher.py S.json S.tsv T.json OUT_PREFIX [--pins PINS.tsv]

Writes OUT_PREFIX.tsv (rows for T, mapping format) and OUT_PREFIX.match.json (the class, field and
method correspondences with scores, plus what stayed unmatched).

PINS.tsv settles class pairs the scores get wrong, one `S_CLASS<TAB>T_CLASS` per line (# comments
allowed). S_CLASS is S's obfuscated name or its mapped name (full path or simple name).
Use `-<TAB>T_CLASS` or `S_CLASS<TAB>-` to leave that class unpaired.
"""
import json, sys, re, time
from collections import defaultdict, Counter
from difflib import SequenceMatcher

from deadcode import uncalled_methods

HEADER = "kind\tclass\tmember\tdesc\tslot\tstart\tname\tcomment"
DESC_CLASS = re.compile(r"L([^;]+);")


def load_jar(path):
    d = json.load(open(path, encoding="utf8"))
    jar = {"classes": {}, "fields": {}, "methods": {}}
    for c in d["classes"]:
        jar["classes"][c["name"]] = c
        for f in c["fields"]:
            jar["fields"][(c["name"], f["name"], f["desc"])] = dict(f, owner=c["name"])
        for m in c["methods"]:
            jar["methods"][(c["name"], m["name"], m["desc"])] = dict(m, owner=c["name"])
    return jar


def load_tsv(path):
    rows = []
    with open(path, encoding="utf8") as fh:
        next(fh)
        for line in fh:
            line = line.rstrip("\n").rstrip("\r")
            if not line:
                continue
            cells = line.split("\t")
            cells += [""] * (8 - len(cells))
            rows.append(cells[:8])
    return rows


REAL_SHORT = {"run", "get", "put", "add", "set", "end", "out", "err", "<init>", "<clinit>"}


def is_obf(name):
    # obfuscated names are one to three letters (647+ use three); a few real names are as short
    return len(name) <= 2 or (len(name) == 3 and name.isalpha() and name not in REAL_SHORT)


def param_types(desc):
    """JVM descriptor -> (list of param type strings, return type)."""
    i, out = 1, []
    while desc[i] != ")":
        j = i
        while desc[j] == "[":
            j += 1
        if desc[j] == "L":
            j = desc.index(";", j)
        out.append(desc[i:j + 1])
        i = j + 1
    return out, desc[i + 1:]


def slot_size(t):
    return 2 if t in ("J", "D") else 1


class Side:
    def __init__(self, jar):
        self.jar = jar
        self.internal = set(jar["classes"])
        self.supers = {n: c["super"] for n, c in jar["classes"].items()}
        self.strings = {}
        for n, c in jar["classes"].items():
            s = set()
            for m in c["methods"]:
                if m["body"]:
                    for pc, ln, op, arg in m["body"]["code"]:
                        if op == "Ldc" and isinstance(arg, dict) and "s" in arg:
                            s.add(arg["s"])
            self.strings[n] = s

    def resolve_field(self, owner, name, desc):
        o = owner
        while o in self.internal:
            if (o, name, desc) in self.jar["fields"]:
                return (o, name, desc)
            o = self.supers.get(o)
        return None

    def resolve_method(self, owner, name, desc):
        o = owner
        while o in self.internal:
            if (o, name, desc) in self.jar["methods"]:
                return (o, name, desc)
            o = self.supers.get(o)
        # interface / external
        return None


class Matcher:
    def __init__(self, S, T, s_rows, pins=()):
        self.S, self.T = Side(S), Side(T)
        self.s_rows = s_rows
        self.pins = {a: b for a, b in pins if a != "-" and b != "-"}
        self.unpaired_s = {a for a, b in pins if b == "-"}
        self.unpaired_t = {b for a, b in pins if a == "-"}
        self.cls = {}      # S class -> T class
        self.fld = {}      # S field key -> T field key
        self.mth = {}      # S method key -> T method key
        self.score = {}
        self.mvotes = {}
        self._inv_fixed = None  # T class -> S class while self.cls cannot change (see match_methods)
        # scattered statics (relocation targets in the source mapping) say nothing about a class
        self.scattered = any("." in r[6] for r in s_rows if r[0] in ("field", "method"))
        # T methods no call reaches (the obfuscator's leftover copies; lazarus leaves them out):
        # never match candidates
        self.t_dead = uncalled_methods(T["classes"])
        print(f"T methods never called (left out of matching): {len(self.t_dead)}", flush=True)
        self.s_dead = uncalled_methods(S["classes"])
        if self.s_dead:
            print(f"S methods never called (left out of matching): {len(self.s_dead)}", flush=True)
        # T classes with real names S lacks (bundled libraries: org/bouncycastle, org/json, ...; any
        # class in a package, even DSA or Mac) are not obfuscated code: they pair with nothing, and
        # their members neither
        self.t_real = {n for n in self.T.internal if ("/" in n or not is_obf(n)) and n not in self.S.internal}
        if self.t_real:
            print(f"T classes with real names S lacks (left out of matching): {len(self.t_real)}", flush=True)
        self.dummy_slots = defaultdict(set)  # S method -> slots named dummy
        self.named_slots = defaultdict(set)  # S method -> slots with a param row
        for r in s_rows:
            if r[0] == "param" and r[4].isdigit():
                self.named_slots[(r[1], r[2], r[3])].add(int(r[4]))
                if r[6] == "dummy":
                    self.dummy_slots[(r[1], r[2], r[3])].add(int(r[4]))

    # ---------- descriptor translation ----------
    def s_type(self, t):
        """an S type in T's namespace (unknown internal classes -> ?)"""
        def sub(m):
            n = m.group(1)
            if n in self.S.internal:
                return "L" + self.cls.get(n, "?") + ";"
            return m.group(0)
        return DESC_CLASS.sub(sub, t)

    def t_type(self, t):
        inv = self._inv_fixed if self._inv_fixed is not None else self.inv_cls
        def sub(m):
            n = m.group(1)
            if n in self.T.internal:
                return "L" + (n if n in inv else "?") + ";"
            return m.group(0)
        return DESC_CLASS.sub(sub, t)

    @property
    def inv_cls(self):
        return {v: k for k, v in self.cls.items()}

    # ---------- class matching ----------
    def class_features(self, side, name, typer):
        c = side.jar["classes"][name]
        sup = c["super"]
        sup = typer("L" + sup + ";") if sup else "-"
        # instance members only: the obfuscator scatters statics differently in every build, and
        # uncalled leftovers say nothing either
        dead = self.t_dead if side is self.T else self.s_dead
        f = Counter((fl["static"], typer(fl["desc"])) for fl in c["fields"] if not (fl["static"] and self.scattered))
        m = Counter()
        strings = set()
        for mt in c["methods"]:
            if (mt["static"] and self.scattered) or (name, mt["name"], mt["desc"]) in dead:
                continue
            nm = mt["name"] if not is_obf(mt["name"]) else "~"
            ps, r = param_types(mt["desc"])
            m[(mt["static"], nm, len(ps), typer(r))] += 1
            if mt["body"]:
                for _, _, op, arg in mt["body"]["code"]:
                    if op == "Ldc" and isinstance(arg, dict) and "s" in arg:
                        strings.add(arg["s"])
        return sup, f, m, strings, tuple(sorted(c["interfaces"]))

    @staticmethod
    def overlap(a, b):
        if not a and not b:
            return 1.0
        inter = sum((a & b).values()) if isinstance(a, Counter) else len(a & b)
        tot = max(sum(a.values()), sum(b.values())) if isinstance(a, Counter) else max(len(a), len(b))
        return inter / tot if tot else 1.0

    def match_classes(self, rounds=3):
        reserved_t = set(self.pins.values()) | self.unpaired_t
        fixed = {n: n for n in (self.S.internal & self.T.internal) - self.unpaired_s - reserved_t
                 if ("/" in n or not is_obf(n)) and n not in self.pins}
        fixed.update(self.pins)
        self.cls.update(fixed)
        used_t = set(fixed.values()) | self.unpaired_t
        for _ in range(rounds):
            sfe = {n: self.class_features(self.S, n, self.s_type)
                   for n in self.S.internal - self.unpaired_s - fixed.keys()}
            tfe = {n: self.class_features(self.T, n, self.t_type) for n in self.T.internal - used_t - self.t_real}
            # matched instance members vote for their owners
            cv = defaultdict(Counter)
            for a, b in list(self.mth.items()) + list(self.fld.items()):
                sm_ = self.S.jar["methods"].get(a) or self.S.jar["fields"].get(a)
                if sm_ and not sm_["static"]:
                    cv[a[0]][b[0]] += 1
            pairs = []
            for sn, (ssup, sf, sm, ss, si) in sfe.items():
                tot = sum(cv[sn].values())
                nsm, nsf = sum(sm.values()), sum(sf.values())
                s_if = bool(self.S.jar["classes"][sn]["access"] & 0x200)
                for tn, (tsup, tf, tm, ts, ti) in tfe.items():
                    if s_if != bool(self.T.jar["classes"][tn]["access"] & 0x200):
                        continue
                    ntm, ntf = sum(tm.values()), sum(tf.values())
                    if not cv[sn][tn] and (ntm > 3 * nsm + 4 or nsm > 3 * ntm + 4 or ntf > 3 * nsf + 4 or nsf > 3 * ntf + 4):
                        continue
                    sc = (2.0 * (ssup == tsup) + 3.0 * self.overlap(sf, tf) + 3.0 * self.overlap(sm, tm)
                          + 3.0 * self.overlap(ss, ts) + 1.0 * (si == ti))
                    if tot:
                        sc += 4.0 * cv[sn][tn] / tot
                    pairs.append((sc, sn, tn))
            pairs.sort(reverse=True)
            new, assigned_t = dict(fixed), set(used_t)
            for sc, sn, tn in pairs:
                if sn in new or tn in assigned_t or sc < 4.8:
                    continue
                new[sn] = tn
                assigned_t.add(tn)
                self.score[("class", sn)] = sc
            self.cls = new

    # ---------- tokens ----------
    def tokens(self, side_name, m):
        return self.token_seq(side_name, m)[0]

    @staticmethod
    def strip_multipliers(toks):
        """Drop field multipliers (`x * -1598334121`, the obfuscator's per-build constants) so a jar
        that has them compares with one that does not: an `Ldc:big` with the IMul/LMul it feeds,
        directly or across the field read or load it multiplies. Returns the kept indices."""
        keep, skip, n = [], set(), len(toks)
        for j, t in enumerate(toks):
            if j in skip:
                continue
            if t == "Ldc:big":
                for span in (1, 2, 3):
                    if j + span < n and toks[j + span] in ("IMul", "LMul") and all(
                            toks[j + q].startswith(("GetField", "GetStatic", "ALoad", "ILoad", "LLoad"))
                            for q in range(1, span)):
                        skip.add(j + span)
                        break
                else:
                    keep.append(j)
                continue
            keep.append(j)
        return keep

    def token_seq(self, side_name, m):
        """(tokens, the code index of each token) for a method body, multipliers left out."""
        side = self.S if side_name == "S" else self.T
        out = []
        if not m["body"]:
            return out, []
        inv_f = self.inv_fld if side_name == "T" else None
        inv_m = self.inv_mth if side_name == "T" else None
        typer = self.s_type if side_name == "S" else self.t_type
        for pc, ln, op, arg in m["body"]["code"]:
            if op in ("GetStatic", "PutStatic", "GetField", "PutField") and arg:
                k = side.resolve_field(*arg)
                if k is None:
                    tok = op + ":" + "/".join(arg)
                elif side_name == "S":
                    tok = op + ":" + ("/".join(self.fld[k]) if k in self.fld else "?" + typer(k[2]))
                else:
                    tok = op + ":" + ("/".join(k) if k in inv_f else "?" + typer(k[2]))
            elif op.startswith("Invoke") and arg:
                k = side.resolve_method(*arg)
                if k is None:
                    tok = op + ":" + (arg[1] + typer(arg[2]) if arg[0] in side.internal else "/".join(arg))
                elif side_name == "S":
                    tok = op + ":" + ("/".join(self.mth[k]) if k in self.mth else "?" + str(len(param_types(k[2])[0])) + typer(param_types(k[2])[1]))
                else:
                    tok = op + ":" + ("/".join(k) if k in inv_m else "?" + str(len(param_types(k[2])[0])) + typer(param_types(k[2])[1]))
            elif op in ("New", "ANewArray", "CheckCast", "InstanceOf"):
                tok = op + ":" + typer("L" + arg + ";")
            elif op == "MultiANewArray":
                tok = op + ":" + typer("L" + arg[0] + ";")
            elif op in ("ILoad", "LLoad", "FLoad", "DLoad", "ALoad", "IStore", "LStore", "FStore", "DStore", "AStore", "Ret"):
                tok = op
            elif op == "IInc":
                tok = op + ":" + str(arg["delta"])
            elif op.startswith("If") or op in ("Goto", "Jsr"):
                tok = op
            elif op in ("TableSwitch", "LookupSwitch"):
                tok = op
            elif op == "Ldc" and isinstance(arg, dict) and ("i" in arg or "j" in arg) and abs(int(arg.get("i", arg.get("j", 0)))) > 32767:
                tok = "Ldc:big"   # 742's field multipliers and other per-build constants
            else:
                tok = op + (":" + json.dumps(arg, sort_keys=True) if arg is not None else "")
            out.append(tok)
        keep = self.strip_multipliers(out)
        return [out[j] for j in keep], keep

    @property
    def inv_fld(self):
        return {v: k for k, v in self.fld.items()}

    @property
    def inv_mth(self):
        return {v: k for k, v in self.mth.items()}

    # ---------- method matching ----------
    def core_params(self, key):
        ps, r = param_types(key[2])
        m = self.S.jar["methods"][key]
        slot = 0 if m["static"] else 1
        core = []
        for p in ps:
            if slot not in self.dummy_slots.get(key, ()):
                core.append(p)
            slot += slot_size(p)
        return core, r

    def unnamed_primitive(self, key):
        """Whether S's method has a primitive parameter its mapping leaves unnamed: possibly a
        dummy the mapping does not call one, which T may lack."""
        ps, _ = param_types(key[2])
        slot = 0 if self.S.jar["methods"][key]["static"] else 1
        for p in ps:
            if p in ("I", "B", "Z", "S") and slot not in self.named_slots.get(key, ()):
                return True
            slot += slot_size(p)
        return False

    def desc_compatible(self, skey, tkey):
        core, sr = self.core_params(skey)
        tps, tr = param_types(tkey[2])
        if self.s_type(sr) != self.t_type(tr) and "?" not in self.s_type(sr) + self.t_type(tr):
            return False
        if self.t_type(tr)[:1] != self.s_type(sr)[:1]:
            return False
        core = [self.s_type(p) for p in core]
        tps2 = [self.t_type(p) for p in tps]
        optional = self.unnamed_primitive(skey)
        extra = len(tps2) - len(core)
        if extra > 1 or extra < (-1 if optional else 0):
            return False
        # every core param needs its own T param, in any order (the obfuscator reorders parameters
        # between builds); the one left over, if any, is T's dummy: a primitive. One unnamed
        # primitive of S's may go without (a dummy S's mapping does not call one).
        left, missed = list(tps2), []
        for p in sorted(core, key=lambda p: "?" in p):     # exact types first
            i = next((i for i, q in enumerate(left) if q == p), None)
            if i is None:
                i = next((i for i, q in enumerate(left) if ("?" in p or "?" in q) and p[:1] == q[:1]
                          and p.count("[") == q.count("[")), None)
            if i is None:
                missed.append(p)
                continue
            del left[i]
        if missed and not (optional and len(missed) == 1 and missed[0] in ("I", "B", "Z", "S") and not left):
            return False
        return all(p in ("I", "B", "Z", "S") for p in left)

    def match_methods(self, threshold=0.5):
        # self.cls does not change while methods are matched: build its inverse once, not once per
        # t_type call (millions of descriptor checks; this was ~75% of a match's time)
        self._inv_fixed = self.inv_cls
        try:
            return self._match_methods(threshold)
        finally:
            self._inv_fixed = None

    def _match_methods(self, threshold):
        S, T = self.S.jar, self.T.jar
        inv_c = self.inv_cls
        stoks = {k: self.tokens("S", m) for k, m in S["methods"].items() if k not in self.s_dead}
        ttoks = {k: self.tokens("T", m) for k, m in T["methods"].items() if k not in self.t_dead}
        cands = []
        t_by_owner = defaultdict(list)
        t_static = defaultdict(list)   # (return shape, param count) -> static methods
        tcount = {k: Counter(v) for k, v in ttoks.items()}
        for tk, tm in T["methods"].items():
            if tk in self.t_dead or tk[0] in self.t_real:
                continue
            if not is_obf(tk[1]) and tk[1] not in ("<init>", "<clinit>"):
                continue
            if tm["static"]:
                ps, r = param_types(tk[2])
                t_static[(r[:1], len(ps))].append(tk)
            else:
                t_by_owner[tk[0]].append(tk)
        for sk, sm in S["methods"].items():
            if sk in self.s_dead:
                continue
            if not is_obf(sk[1]) and sk[1] not in ("<init>", "<clinit>"):
                # JDK-named: same name in the matched class
                tc = self.cls.get(sk[0])
                tk = (tc, sk[1], self.s_type(sk[2]))
                if tk in T["methods"] and tk not in self.t_dead:
                    cands.append((10.0, sk, tk))
                continue
            if sm["static"]:
                core, sr = self.core_params(sk)
                pool = t_static.get((sr[:1], len(core)), []) + t_static.get((sr[:1], len(core) + 1), [])
                if core and self.unnamed_primitive(sk):
                    pool += t_static.get((sr[:1], len(core) - 1), [])
                pool = [tk for tk in pool if (sk[1] == "<clinit>") == (tk[1] == "<clinit>")]
                if sk[1] == "<clinit>":
                    pool = [tk for tk in pool if tk[0] == self.cls.get(sk[0])]
            else:
                tc = self.cls.get(sk[0])
                pool = [tk for tk in t_by_owner.get(tc, []) if (sk[1] == "<init>") == (tk[1] == "<init>")]
            st = stoks[sk]
            sc_c = Counter(st)
            ls = len(st)
            quick = []
            for tk in pool:
                lt = len(ttoks[tk])
                if lt < ls * 0.5 - 6 or lt > ls * 2 + 6:
                    continue
                if not self.desc_compatible(sk, tk):
                    continue
                if not st and not lt:
                    quick.append((0.6, tk))
                    continue
                q = 2.0 * sum((sc_c & tcount[tk]).values()) / (ls + lt)
                if q >= threshold:
                    quick.append((q, tk))
            quick.sort(key=lambda x: -x[0])
            v = self.mvotes.get(sk)
            keep = quick[:8] + [x for x in quick[8:] if v and v[x[1]]]
            for q, tk in keep:
                tt = ttoks[tk]
                if not st and not tt:
                    sc = 0.6
                else:
                    sc = SequenceMatcher(None, st, tt, autojunk=False).ratio() if len(st) * len(tt) < 4_000_000 else q
                if sk[0] in self.cls and self.cls[sk[0]] == tk[0]:
                    sc += 0.05
                v = self.mvotes.get(sk)
                if v:
                    sc += 0.5 * v[tk] / sum(v.values())
                cands.append((sc, sk, tk))
        cands.sort(key=lambda x: -x[0])
        # mutual best: an S method takes its best T method if that T method's best is it, or clearly
        best_s, best_t = {}, {}
        for sc, sk, tk in cands:
            best_s.setdefault(sk, []).append((sc, tk))
            best_t.setdefault(tk, []).append((sc, sk))
        new, used = {}, set()
        for sc, sk, tk in cands:
            if sk in new or tk in used or sc < threshold:
                continue
            # ambiguity: a second candidate almost as good for either side -> skip for now
            s2 = [x for x in best_s[sk] if x[1] != tk and x[1] not in used]
            t2 = [x for x in best_t[tk] if x[1] != sk and x[1] not in new]
            if (s2 and s2[0][0] > sc - 0.02 and sc < 9) or (t2 and t2[0][0] > sc - 0.02 and sc < 9):
                continue
            new[sk] = tk
            used.add(tk)
            self.score[("method", sk)] = round(sc, 3)
        self.mth = new
        return stoks, ttoks

    # ---------- alignment-based votes ----------
    def align(self, sk, tk):
        sm, tm = self.S.jar["methods"][sk], self.T.jar["methods"][tk]
        (st, si), (tt, ti) = self.token_seq("S", sm), self.token_seq("T", tm)
        sm_ = SequenceMatcher(None, st, tt, autojunk=False)
        pairs = []
        for tag, i1, i2, j1, j2 in sm_.get_opcodes():
            if tag == "equal" or (tag == "replace" and i2 - i1 == j2 - j1):
                w = (1.0 if i2 - i1 >= 4 else 0.4) if tag == "equal" else 0.0
                for a, b in zip(range(i1, i2), range(j1, j2)):
                    pairs.append((si[a], ti[b], w))   # code indices, not token positions
        return pairs

    def vote_members(self):
        fv, mv = defaultdict(Counter), defaultdict(Counter)
        S, T = self.S.jar, self.T.jar
        self.alignments = {}
        for sk, tk in self.mth.items():
            sm, tm = S["methods"][sk], T["methods"][tk]
            if not sm["body"] or not tm["body"]:
                continue
            pairs = self.align(sk, tk)
            self.alignments[sk] = pairs
            sc, tc = sm["body"]["code"], tm["body"]["code"]
            for a, b, _eq in pairs:
                so, sa = sc[a][2], sc[a][3]
                to, ta = tc[b][2], tc[b][3]
                if so != to or not sa or not ta:
                    continue
                if so in ("GetStatic", "PutStatic", "GetField", "PutField"):
                    x, y = self.S.resolve_field(*sa), self.T.resolve_field(*ta)
                    if x and y and y[0] not in self.t_real:
                        fv[x][y] += 1
                elif so.startswith("Invoke"):
                    x, y = self.S.resolve_method(*sa), self.T.resolve_method(*ta)
                    if x and y and y[0] not in self.t_real and (
                        x[1] == y[1] or (is_obf(x[1]) and is_obf(y[1]))
                    ):
                        mv[x][y] += 1
        return fv, mv

    def assign_votes(self, votes, existing, kind, min_votes=1):
        cand = []
        for x, c in votes.items():
            tot = sum(c.values())
            y, n = c.most_common(1)[0]
            cand.append((n / tot, n, x, y))
        cand.sort(reverse=True)
        used = set(existing.values())
        for share, n, x, y in cand:
            if x in existing or y in used or n < min_votes or share < 0.6:
                continue
            if kind == "field":
                sx, ty = self.S.jar["fields"][x], self.T.jar["fields"][y]
                if self.s_type(sx["desc"]) != self.t_type(ty["desc"]) and "?" not in self.s_type(sx["desc"]) + self.t_type(ty["desc"]):
                    continue
                if sx["static"] != ty["static"]:
                    continue
            existing[x] = y
            used.add(y)
            self.score[(kind, x)] = f"votes {n}/{sum(votes[x].values())}"

    def fields_by_order(self):
        """leftover fields of matched classes: same type, in declaration order"""
        used = set(self.fld.values())
        for sc, tc in self.cls.items():
            sf = [ (sc, f["name"], f["desc"]) for f in self.S.jar["classes"][sc]["fields"]]
            tf = [ (tc, f["name"], f["desc"]) for f in self.T.jar["classes"][tc]["fields"]]
            sl = [k for k in sf if k not in self.fld]
            tl = [k for k in tf if k not in used]
            by_type_s, by_type_t = defaultdict(list), defaultdict(list)
            for k in sl:
                f = self.S.jar["fields"][k]
                by_type_s[(f["static"], self.s_type(k[2]))].append(k)
            for k in tl:
                f = self.T.jar["fields"][k]
                by_type_t[(f["static"], self.t_type(k[2]))].append(k)
            for ty, ss in by_type_s.items():
                ts = by_type_t.get(ty, [])
                if len(ss) == len(ts) and len(ss) <= 3:
                    for a, b in zip(ss, ts):
                        self.fld[a] = b
                        used.add(b)
                        self.score[("field", a)] = f"order {len(ss)}"

    def run(self):
        self.match_classes()
        print(f"[init] classes={len(self.cls)}", flush=True)
        for it in range(3):
            self.match_methods(threshold=0.55 if it == 0 else 0.45)
            fv, mv = self.vote_members()
            self.mvotes = mv
            self.assign_votes(fv, self.fld, "field")
            # method votes only fill in methods the descriptor/body pass left out
            self.assign_votes(mv, self.mth, "method")
            self.match_classes(rounds=1)
            print(f"[round {it+1}/3] classes={len(self.cls)} methods={len(self.mth)} fields={len(self.fld)}", flush=True)
        # final pass keeping votes
        saved = dict(self.mth)
        self.match_methods(threshold=0.45)
        for k, v in saved.items():
            if k not in self.mth and v not in self.mth.values():
                self.mth[k] = v
        fv, mv = self.vote_members()
        self.assign_votes(fv, self.fld, "field")
        self.assign_votes(mv, self.mth, "method")
        self.fields_by_order()
        self.vote_members()  # refresh alignments
        print(f"[final] classes={len(self.cls)} methods={len(self.mth)} fields={len(self.fld)}", flush=True)

    # ---------- transfer ----------
    @staticmethod
    def trailer(m):
        """instruction indexes of the obfuscator's error wrapper (reporterror("<n>, " + args...))"""
        code = m["body"]["code"]
        out = set()
        for _s, _e, h in m["body"]["handlers"]:
            i = next((k for k, ins in enumerate(code) if ins[0] == h), None)
            if i is None or i + 3 >= len(code):
                continue
            ldc = code[i + 3]
            if code[i + 1][2] == "New" and code[i + 1][3] == "java/lang/StringBuffer" and ldc[2] == "Ldc"                     and isinstance(ldc[3], dict) and re.match(r"^-?\d+, $", ldc[3].get("s", "")):
                k = i
                while k < len(code) and code[k][2] != "AThrow":
                    out.add(k)
                    k += 1
        return out

    def slot_map(self, sk, tk):
        """S slot -> T slot for a matched method, from aligned local accesses"""
        sm, tm = self.S.jar["methods"][sk], self.T.jar["methods"][tk]
        votes = defaultdict(Counter)
        if sk in self.alignments:
            sc, tc = sm["body"]["code"], tm["body"]["code"]
            s_tr, t_tr = self.trailer(sm), self.trailer(tm)
            for a, b, eq in self.alignments[sk]:
                if a in s_tr or b in t_tr:
                    continue
                so, to = sc[a][2], tc[b][2]
                if so == to and (so.endswith("Load") or so.endswith("Store") or so == "IInc"):
                    ss = sc[a][3] if so != "IInc" else sc[a][3]["index"]
                    ts = tc[b][3] if to != "IInc" else tc[b][3]["index"]
                    votes[ss][ts] += eq if eq else 0.05
        self.__dict__.setdefault("_svotes", {})[(sk, tk)] = votes
        return {s: c.most_common(1)[0][0] for s, c in votes.items()}

    def transfer(self):
        S, T = self.S.jar, self.T.jar
        out = []
        unplaced = []
        rows_by_kind = defaultdict(list)
        for r in self.s_rows:
            rows_by_kind[r[0]].append(r)
        cls_name = {}
        for r in rows_by_kind["class"]:
            if r[1] in self.cls:
                out.append(["class", self.cls[r[1]], "", "", "", "", r[6], r[7]])
                cls_name[self.cls[r[1]]] = r[6]
            else:
                unplaced.append(r)
        for r in rows_by_kind["applet"]:
            out.append(r)
        for r in rows_by_kind["field"]:
            k = (r[1], r[2], r[3])
            if k in self.fld:
                t = self.fld[k]
                out.append(["field", t[0], t[1], t[2], "", "", r[6], r[7]])
            else:
                unplaced.append(r)
        for r in rows_by_kind["jni"]:
            k = (r[1], r[2], r[3])
            if k in self.fld:
                t = self.fld[k]
                out.append(["jni", t[0], t[1], t[2], "", "", r[6], r[7]])
                rows_by_kind["jni_done"].append(r)
        jni_fields = {id(r) for r in rows_by_kind["jni_done"]}
        for r in rows_by_kind["method"] + rows_by_kind["sync"] + rows_by_kind["maybe_async"] + [r for r in rows_by_kind["jni"] if id(r) not in jni_fields]:
            k = (r[1], r[2], r[3])
            if k in self.mth:
                t = self.mth[k]
                if r[0] == "method" and not is_obf(t[1]) and t[1] not in ("<init>", "<clinit>") and r[6] != t[1]:
                    out.append(["method", *t, "", "", t[1], "original name from the target jar"])
                else:
                    out.append([r[0], *t, "", "", r[6], r[7]])
            else:
                unplaced.append(r)
        # params and locals
        twebs = {k: m["webs"] for k, m in T["methods"].items()}
        swebs = {k: m["webs"] for k, m in S["methods"].items()}
        smaps = {}
        lost_locals = 0
        for r in rows_by_kind["param"] + rows_by_kind["local"]:
            sk = (r[1], r[2], r[3])
            if sk not in self.mth:
                unplaced.append(r)
                continue
            tk = self.mth[sk]
            if sk not in smaps:
                smaps[sk] = self.slot_map(sk, tk)
            slot = int(r[4])
            if r[0] == "param":
                tslot = self.param_map(sk, tk, smaps[sk]).get(slot if r[6] != "dummy" else "dummy")
                if tslot is None:
                    unplaced.append(r)
                    continue
                out.append(["param", tk[0], tk[1], tk[2], str(tslot), "", r[6], ""])
            else:
                start = int(r[5])
                t = self.local_key(sk, tk, slot, start, smaps[sk])
                if t is None:
                    unplaced.append(r)
                    lost_locals += 1
                    continue
                out.append(["local", tk[0], tk[1], tk[2], str(t[0]), str(t[1]), r[6], ""])
        # duplicate keys: keep first
        seen, final = set(), []
        for row in out:
            key = (row[0], row[1], row[2], row[3], row[4], row[5]) if row[0] != "applet" else ("applet", row[6])
            if key in seen:
                continue
            seen.add(key)
            final.append(row)
        return final, unplaced

    def param_map(self, sk, tk, smap):
        """S param slot -> T param slot for a matched method (key "dummy" -> T's dummy slot)"""
        cache = self.__dict__.setdefault("_pmap", {})
        if (sk, tk) in cache:
            return cache[(sk, tk)]
        sm, tm = self.S.jar["methods"][sk], self.T.jar["methods"][tk]
        sps, _ = param_types(sk[2])
        tps, _ = param_types(tk[2])
        s_entry = sm["entry_slots"][(0 if sm["static"] else 1):]
        t_entry = tm["entry_slots"][(0 if tm["static"] else 1):]
        dummies = self.dummy_slots.get(sk, set())
        core = [(s, self.s_type(t)) for s, t in zip(s_entry, sps) if s not in dummies]
        tl = [(s, self.t_type(t)) for s, t in zip(t_entry, tps)]
        t_uses = {w["slot"]: len(w["uses"]) for w in tm["webs"] if w["entry"]}

        def compat(a, b):
            return a == b or (("?" in a or "?" in b) and a[:1] == b[:1] and a.count("[") == b.count("["))

        votes = self.__dict__.get("_svotes", {}).get((sk, tk), {})
        cells = []
        for c_slot, c_type in core:
            for t_slot, t_type in tl:
                if compat(c_type, t_type):
                    n = votes.get(c_slot, {}).get(t_slot, 0) if votes else 0
                    cells.append((n, c_slot, t_slot))
        cells.sort(reverse=True)
        out, used = {}, set()
        voted = [c for c in cells if c[0] > 0]
        cs = sorted({c[1] for c in voted})
        if 0 < len(cs) <= 7:
            # the assignment with the most votes in all
            opts = {c: [(n, t) for n, cc, t in voted if cc == c] for c in cs}
            best = [0.0, {}]
            def dfs(i, used_t, tot, cur):
                if i == len(cs):
                    if tot > best[0]:
                        best[0], best[1] = tot, dict(cur)
                    return
                c = cs[i]
                dfs(i + 1, used_t, tot, cur)
                for n, t in opts[c]:
                    if t not in used_t:
                        cur[c] = t
                        dfs(i + 1, used_t | {t}, tot + n, cur)
                        del cur[c]
            dfs(0, frozenset(), 0.0, {})
            out = best[1]
            used = set(out.values())
        else:
            for n, c_slot, t_slot in cells:
                if n == 0 or c_slot in out or t_slot in used:
                    continue
                out[c_slot] = t_slot
                used.add(t_slot)
        # params never read in either body: the one compatible slot left, if only one
        for c_slot, c_type in core:
            if c_slot in out:
                continue
            left = [t for t, ty in tl if t not in used and compat(c_type, ty)]
            if len(left) == 1 and len(tl) - len(used) <= (2 if len(tl) > len(core) else 1):
                out[c_slot] = left[0]
                used.add(left[0])
        left = [(t_uses.get(t, 0), t) for t, ty in tl if t not in used and ty in ("I", "B", "Z", "S")]
        if len(tl) == len(core) + 1 and len(left) == 1:
            out["dummy"] = left[0][1]
        cache[(sk, tk)] = out
        return out

    def param_slot(self, sk, tk, slot, smap, name):
        sm, tm = self.S.jar["methods"][sk], self.T.jar["methods"][tk]
        tps, _ = param_types(tk[2])
        t_entry = tm["entry_slots"][(0 if tm["static"] else 1):]
        if name == "dummy":
            # T's unused primitive param not hit by any core mapping
            core_t = {smap.get(s) for s in sm["entry_slots"] if s not in self.dummy_slots.get(sk, ())}
            cand = [s for s, p in zip(t_entry, tps) if s not in core_t and p in ("I", "B", "Z", "S")]
            return cand[-1] if cand else None
        if slot in smap and smap[slot] in t_entry:
            return smap[slot]
        # by position among core params
        s_entry = sm["entry_slots"][(0 if sm["static"] else 1):]
        core_s = [s for s in s_entry if s not in self.dummy_slots.get(sk, ())]
        if slot not in core_s:
            return None
        idx = core_s.index(slot)
        core_t = [s for s, p in zip(t_entry, tps)]
        # drop T's extra (dummy) param if T has one more than S core
        if len(core_t) == len(core_s) + 1:
            dummy = self.param_slot(sk, tk, -1, smap, "dummy")
            core_t = [s for s in core_t if s != dummy]
        if len(core_t) != len(core_s):
            return None
        return core_t[idx]

    def local_key(self, sk, tk, slot, start, smap):
        sm, tm = self.S.jar["methods"][sk], self.T.jar["methods"][tk]
        if not sm["body"] or not tm["body"] or sk not in self.alignments:
            return None
        sc, tc = sm["body"]["code"], tm["body"]["code"]
        sweb = None
        for w in sm["webs"]:
            if w["slot"] == slot and w["start"] == start:
                sweb = w
                break
        if sweb is None:
            return None
        amap = {a: b for a, b, eq in self.alignments[sk] if eq}
        weak = {a: b for a, b, eq in self.alignments[sk] if not eq}
        s_index = {ins[0]: i for i, ins in enumerate(sc)}
        t_by_pc = {ins[0]: i for i, ins in enumerate(tc)}
        # every def and use of the S web, aligned into T, votes for the T web holding it
        t_web_of = {}
        for wi, w in enumerate(tm["webs"]):
            for pc in w["defs"] + w["uses"]:
                t_web_of[pc] = wi
        votes = Counter()
        first_def_vote = None
        for pc in sorted(sweb["defs"]) + sweb["uses"]:
            i = s_index.get(pc)
            if i is None or (i not in amap and i not in weak):
                continue
            j = amap[i] if i in amap else weak[i]
            tpc = tc[j][0]
            if tpc in t_web_of and tc[j][2] == sc[i][2]:
                votes[t_web_of[tpc]] += 1.0 if i in amap else 0.1
                if first_def_vote is None and pc in sweb["defs"]:
                    first_def_vote = t_web_of[tpc]
        if not votes:
            return None
        wi, n = votes.most_common(1)[0]
        if n < 0.5 * sum(votes.values()):
            return None
        w = tm["webs"][wi]
        if w["entry"] and start != 0:
            return None
        return (w["slot"], w["start"])


def write_tsv(path, rows):
    order = {"class": 0, "field": 1, "method": 2, "param": 3, "local": 4, "jni": 5, "sync": 6, "maybe_async": 6}
    with open(path, "w", encoding="utf8", newline="\n") as fh:
        fh.write(HEADER + "\n")
        applets = [r for r in rows if r[0] == "applet"]
        rest = [r for r in rows if r[0] != "applet"]
        # group by class like the hand-made files: class row, then its members
        by_class = defaultdict(list)
        for r in rest:
            by_class[r[1]].append(r)
        for c in sorted(by_class, key=lambda n: (len(n), n)):
            rs = by_class[c]
            rs.sort(key=lambda r: (order[r[0]] if r[0] in ("class", "field") else 2,
                                   "" if r[0] in ("class", "field") else (r[2], r[3]),
                                   order[r[0]], int(r[4] or 0), int(r[5] or 0)))
            for r in rs:
                fh.write("\t".join(r) + "\n")
        for r in applets:
            fh.write("\t".join(r) + "\n")


def load_pins(path, S, T, rows):
    """PINS.tsv lines -> [(S class or '-', T class or '-')]."""
    by_name = {}
    for r in rows:
        if r[0] == "class" and r[6]:
            by_name.setdefault(r[6], r[1])
            by_name.setdefault(r[6].split("/")[-1], r[1])
    pins = []
    pinned_s, pinned_t = {}, {}
    for n, line in enumerate(open(path, encoding="utf8").read().splitlines(), 1):
        line = line.split("#")[0].strip()
        if not line:
            continue
        pair = line.split()
        if len(pair) != 2 or pair == ["-", "-"]:
            sys.exit(f"{path}:{n}: expected a class pair or a class and '-'")
        a, b = pair
        if a != "-" and a not in S["classes"]:
            if a not in by_name:
                sys.exit(f"{path}:{n}: no S class {a!r}")
            a = by_name[a]
        if b != "-" and b not in T["classes"]:
            sys.exit(f"{path}:{n}: no T class {b!r}")
        if a != "-" and a in pinned_s and pinned_s[a] != b:
            sys.exit(f"{path}:{n}: conflicting pins for S class {a!r}")
        if b != "-" and b in pinned_t and pinned_t[b] != a:
            sys.exit(f"{path}:{n}: conflicting pins for T class {b!r}")
        if a != "-":
            pinned_s[a] = b
        if b != "-":
            pinned_t[b] = a
        pins.append((a, b))
    return pins


def main():
    s_json, s_tsv, t_json, out = sys.argv[1:5]
    S, T = load_jar(s_json), load_jar(t_json)
    rows = load_tsv(s_tsv)
    pins = load_pins(sys.argv[sys.argv.index("--pins") + 1], S, T, rows) if "--pins" in sys.argv else ()
    m = Matcher(S, T, rows, pins)
    m.run()
    final, unplaced = m.transfer()
    write_tsv(out + ".tsv", final)
    inv_c, inv_f, inv_m = m.inv_cls, m.inv_fld, m.inv_mth
    report = {
        "classes": {k: [v, m.score.get(("class", k))] for k, v in m.cls.items()},
        "fields": {"|".join(k): ["|".join(v), m.score.get(("field", k))] for k, v in m.fld.items()},
        "methods": {"|".join(k): ["|".join(v), m.score.get(("method", k))] for k, v in m.mth.items()},
        "t_unmatched_classes": sorted(set(T["classes"]) - set(m.cls.values())),
        "t_unmatched_fields": ["|".join(k) for k in T["fields"] if k not in inv_f],
        "t_unmatched_methods": ["|".join(k) for k in T["methods"] if k not in inv_m and k not in m.t_dead],
        "t_dead_methods": ["|".join(k) for k in sorted(m.t_dead)],
        "s_unplaced_rows": ["\t".join(r) for r in unplaced],
    }
    json.dump(report, open(out + ".match.json", "w", encoding="utf8"), indent=1)
    kinds = Counter(r[0] for r in final)
    print(f"rows: {dict(kinds)}; unplaced S rows: {Counter(r[0] for r in unplaced)}")
    print(f"T unmatched: classes {len(report['t_unmatched_classes'])}, fields {len(report['t_unmatched_fields'])}, methods {len(report['t_unmatched_methods'])}")


if __name__ == "__main__":
    main()
