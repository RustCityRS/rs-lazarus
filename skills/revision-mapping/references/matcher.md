# The matcher (carrying names between revisions)

`scripts/matcher.py SOURCE.json SOURCE.tsv TARGET.json OUT` (wrapper: `match.py SRC TGT`) pairs
the source revision's classes, methods and fields with the target's from bytecode alone. It then
re-keys every source row for the target: class/field/method names (relocation targets included),
params, locals, `jni`, `sync` and `maybe_async`. Review carried `sync` and `maybe_async` rows
against the target's bytecode during the [async audit](async-sync.md).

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

   **Pins** (`match.py ... --pins PINS.tsv`, one `S_CLASS<TAB>T_CLASS` per line, S by obfuscated
   or mapped name) fix pairs the scores get wrong; `-<TAB>T_CLASS` keeps a target class unpaired.
   Use them when the class scores are weak, typically across obfuscator generations (see
   §pins below).
2. **Methods.** Candidate pools:
   - instance methods: the matched class;
   - static methods: global, bucketed by return shape and parameter count (statics are scattered);
   - real-named methods: the same name in the matched class.

   The descriptors must be compatible: every source parameter except those its mapping calls
   `dummy` needs its own target parameter of the same type, **in any order** (the obfuscator
   reorders parameters), with at most one target primitive left over (the target's dummy). One
   primitive source parameter the mapping leaves unnamed may go without a partner (a dummy the
   mapping does not call one). Candidates are filtered by body size, ranked by token multiset overlap, and the top 8
   are scored with `difflib.SequenceMatcher` over normalised instruction tokens. Matched calls and
   field accesses become exact tokens, unmatched ones their shape, and large constants `Ldc:big`.
   Field multipliers (an `Ldc:big` and the `IMul`/`LMul` it feeds) are left out of the tokens, so
   a jar that multiplies fields compares with one that does not.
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
6. **Never-called target methods** are left out of matching entirely, and reported as
   `t_dead_methods`. `deadcode.py` decides them with lazarus's own rules
   (`crates/lazarus-ts/src/deadcode.rs`): calls resolve through the class hierarchy, and calls
   made only by dead methods do not count. Matching name and descriptor alone, whatever the class,
   is not enough with one-letter names: `a()V` is called somewhere, so every class's uncalled
   `a()V` copy looked alive (OSRS 1: 2,053 by that test, 2,305 really). In 742 a dead original is
   *more* similar to the source than its live copy (no junk code), and OSRS 1 keeps several dead
   copies of a method: left in, they tie with the live one and nothing matches.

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
- **Obfuscator generations:** OSRS 1 (2013 obfuscator on 2007 code) against 530: field
  multipliers, dummy parameters, reordered parameters and several dead copies per method. Before
  the dead-code, parameter-order and multiplier fixes the match gave 382 methods; after, 456.
  Class scores stayed weak: many target classes have no instance members (scattered statics), and
  530 pairs them with its HD classes. Settle those with pins (§pins).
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
| fields | 1,243 | 131 (most are renames between the two hand mappings) | 358 |
| methods | 580 | 23 | 133 |
| params | 1,419 | 20 | 394 |
| locals | 3,946 | 33 | 1,246 |

(Before the any-order parameters and the multiplier and dead-code rules: methods 563/27/146,
params 1,344/20/469, locals 3,866/33/1,326.)

Compare two drafts of one target from different sources with `agree.py`: their agreement
rate estimates the error rate.

## Pins (§pins)

Use `-<TAB>T_CLASS` to leave a target class unpaired or `S_CLASS<TAB>-` to leave a source
class unpaired. These pins control class pairing. Scattered statics still match independently.

When the class scores cannot be trusted (weak scores, a source class from a subsystem the target
lacks, look-alike tables), settle the pairs by evidence and pin them:

1. List every target class with its pair from each source (`match.json` `classes`, with scores)
   and look where the sources disagree.
2. Decide by structure, not score: field types are the strongest evidence. In OSRS 1, `Square`
   holds one field per scene object type, which named GroundDecor, Wall, GroundObject and Decor
   at once, where 530's scores paired them with its HD classes. Member votes (which source
   class the matched members came from) help too.
3. Keep static-only target classes (no instance fields or live instance methods: holders of
   scattered statics) unpaired with `-`. Their statics match one by one anyway; a pair only puts
   a misleading class name on them. `merge.py` gives such a class a placeholder name.
4. Where one source has a class only as statics (530's `World`, `Pix2D`, `Pix3D` are relocation
   targets) and the target has an instance class, pin it unpaired for that source and pair it
   from a source that has the instance class (289 for OSRS 1).
5. Rerun the matches with `--pins` and merge. Keep the pin files in WORK with a comment on each
   group of pins saying why.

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
