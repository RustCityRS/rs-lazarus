# The matcher (carrying names between revisions)

`scripts/matcher.py SOURCE.json SOURCE.tsv TARGET.json OUT` (wrapper: `match.py SRC TGT`) pairs
the source revision's classes, methods and fields with the target's from bytecode alone. It then
re-keys every source row for the target: class/field/method names (relocation targets included),
params, locals, `jni`, `sync`.

## How it works

1. **Classes.** Real-named classes (`client`, `jaggl/OpenGL`) pin to themselves, if the target has
   them. Then every source×target pair is scored:
   - same superclass +2;
   - field-type multiset overlap ×3;
   - method-shape multiset (name if real, param count, return type) ×3;
   - string-constant overlap ×3;
   - same interfaces +1;
   - share of already-matched instance members that agree ×4.

   It assigns greedily, best first, never pairing a class with an interface, and stops below
   4.8. Where the source mapping relocates statics (scattered statics, 530+), class features use
   instance members only, and never the target's never-called methods.
2. **Methods.** Candidate pools:
   - instance methods: the matched class;
   - static methods: global, bucketed by return shape and parameter count (statics are scattered);
   - real-named methods: the same name in the matched class.

   The descriptors must be compatible: the source's parameters minus those its mapping calls
   `dummy` must be a subsequence of the target's, with at most one extra primitive (the target's
   dummy). Candidates are filtered by body size, ranked by token multiset overlap, and the top 8
   are scored with `difflib.SequenceMatcher` over normalised instruction tokens. Matched calls and
   field accesses become exact tokens, unmatched ones their shape, and large constants `Ldc:big`.
   Call-site votes add a bonus. Assignment is greedy with an ambiguity check, so near-ties stay
   unmatched rather than guessed.
3. **Votes.** Every matched pair is aligned (LCS over tokens). Aligned field accesses vote for
   field pairs; aligned calls vote for method pairs. Fields assign by majority (share ≥ 0.6, same
   static-ness, compatible type), and leftover fields of matched classes by declaration order.
   Rounds repeat (method match → votes → class re-score) three times.
4. **Parameters.** For each matched method, aligned local loads/stores vote for slot pairs, using
   only exactly-equal alignment stretches, weighted by stretch length. The obfuscator's
   `reporterror` trailer is excluded: it loads params in declaration order, which votes
   positionally. The pairing with the **most total votes** wins (exhaustive for ≤7 params). The
   target's leftover unused primitive becomes `dummy`.
5. **Locals.** Each source web's defs and uses are mapped through the alignment to target
   instructions. They vote for the target web containing them, whose `(slot, start)` becomes the
   key.
6. **Never-called target methods** (obfuscated name, not native, never invoked by name+descriptor,
   class declares no natives) are left out of matching entirely, and reported as
   `t_dead_methods`. In 742 a dead original is *more* similar to the source than its live copy
   (no junk code), so without this the names would go to dead code.

## Lessons (each one cost a run)

- **Obfuscated names:** from 647 on they run up to 3 letters, so a ≤2-letter test treats `nea` as
  a real name and pins classes by identical name. `is_obf` = ≤2, or 3 letters not in
  `{run, get, put, add, set, …}`.
- **Parameter order:** the obfuscator reorders parameters between builds (225 `initApplet(height,
  dummy, width)` = 289 `(dummy, width, height)`). Positional mapping is wrong ~8% of the time.
- **Vote noise:** same-length *differing* alignment stretches (junk code) produce noise votes, so
  weight them ~0. Ties are broken by total-assignment score, not greedily.
- **Multipliers:** 742 multiplies field values by per-build constants. Without normalising them,
  similarity collapses.
- **Class/interface pairs:** pairing a class with an interface sends relocated statics into an
  interface, giving thousands of TypeScript parse errors.
- **Leftovers distort features:** counting the target's dead leftovers (or scattered statics) in
  class features makes every 742 class look twice its size, and coverage halves.
- **Far revisions:** 647→742 (95 revisions apart, ~4,400 new instance methods) gives ~70% of
  classes but only ~30% of instance methods and ~20% of statics. Much of the rest is genuinely
  new code. Expect to name it, not match it.
- **Matching cost:** a far match on a 2M-instruction jar takes 5–11 minutes. Run it in the
  background and do other work meanwhile.

## Validation (do this before trusting a new setting)

Match one hand-mapped revision into another and score against its real mapping:

```sh
python match.py 225 289
python score.py d-289-from-225.tsv ../../../clients/rs2/289/mapping.tsv
```

225→289 (64 revisions, a harder gap than any 244–274 target) with the current settings gives:

| kind | right | differ | missing |
|---|---|---|---|
| classes | 63 | 1 | 9 |
| fields | 1,235 | 139 (most are renames between the two hand mappings) | 358 |
| methods | 563 | 27 | 146 |
| params | 1,342 | 20 | 471 |
| locals | 3,867 | 33 | 1,325 |

Compare two drafts of one target from different sources with `agree.py`: their agreement
rate estimates the error rate.

## Special machinery from data (§special)

Some code is easier to name from a table than to match.

**CS2 commands (`cs2names.py`).** Example from one revision (742), which dispatches script
commands through
`afv.i(Lsg;Lrs;B)V`:
- it is a tableswitch on `cmd.anv * -1598334121`, the command id; the multiplier cancels with the
  constructor's (`2074853479 × -1598334121 ≡ 1`);
- each case calls one scattered static handler `(Lrs;X)V`;
- `sg` (the command class) builds its 1,044 constants as `new sg(id, flag)` in `<clinit>`;
- rs-majula's `content/<rev>/pack/cs2_command.pack` gives `id=name`.

So: case id → handler → name, and constant field → id → name. The script finds the live
dispatcher itself in any revision built this way, and needs the revision's own table: ids differ
in every revision. Dead copies of the dispatcher, the interpreter loop and all handlers (742's
class `rl`) exist too; ignore them, lazarus drops them.

**Other tables to look for.** Anything with a per-id instance class and a table elsewhere:
client/server/login/zone protocol classes (id, size), config decoders' opcode switches, varps,
interfaces, enums. Look in rs-majula's `content/<rev>/pack/*.pack` and the server code for each
revision. The same three steps apply: find the switch or the `<clinit>` constructor calls, check
the multiplier cancels, then join by id.
