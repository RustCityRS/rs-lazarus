# Fan-out: residue → workers → verifiers → consistency

What the matcher and the data tables cannot settle goes to parallel worker agents. Nothing here
depends on a particular agent platform. Anything that can run N independent agent sessions with
file and shell access works: a workflow engine, subagents, separate terminals. The orchestrator
prepares inputs, launches workers, waits, then verifies.

## 1. Prepare (orchestrator, no model cost)

```sh
python merge.py REV --primary A [--secondary B --same same-B-A.match.json]
python prune.py REV merged-REV.tsv           # collisions out
python check.py REV merged-REV.tsv           # the draft itself must type-check first
python view.py REV                           # placeholders for everything unnamed
python check.py REV view-REV.tsv --out viewREV   # readable TS with keys in it
python tasks.py REV [REV2 ...] --cap 140             # WORK/tasks/tNN.md + index.json
```

The residue (`residue-REV.json`) has four kinds of item:
- **MISSING:** unnamed. Its placeholder appears in `viewREV/src/...`: `F_<obf>` field,
  `M_<obf>_<n>` method, `P<slot>` param, `L<slot>_<start>` local.
- **CONFLICT:** the two sources gave names from members that do not correspond, so one transfer
  is a mismatch.
- **VERIFY:** named by the secondary source only.
- **DUPLICATE:** one name twice in a scope.

**Group work by class identity across revisions.** One worker owns a class (by its mapped name) in
every revision of the run. A member added in one build and kept for several then gets one name
everywhere. Splitting by revision instead gives four workers four different names for it.

**Sizing:**
- ~140 items per task. VERIFY items are fast, locals in giant methods slow.
- A class bigger than the cap splits by method (mapped name + arity, stable across revisions).
- A unit bigger than 1.4× the cap splits into adjacent-revision pairs, which are near-twins.
- Merge a last tiny bin into its neighbour.

## 2. Workers

Hand each worker `templates/worker-brief.md` (fill in WORK and the task id) and its task file.
For a revision whose remainder is mostly *new* code with no counterpart (a far revision, e.g.
742), use `templates/new-code-brief.md`. The contract:

- **Writes only:** `WORK/frag/<rev>/<task>.tsv` (header + full 8-cell rows, real tabs) and
  `WORK/tasks/<task>.notes.md`. Everything else is read-only, including other workers' files, the
  merged drafts, the view folders and the repo.
- **Keys from `show.py`** or the task list only.
- **Rows only for what it names or changes.** A wrong name outside its list goes into notes, not
  a row (otherwise two workers race on one key). The verifier applies clear notes.
- **Gate before finishing:** `python apply.py <rev> --quiet` for each of its revisions, clean for
  its own file.
- **Structured result:** counts per tag, the unresolved items, and outside-list errors seen.

Run as many at once as the platform allows. 10–16 concurrent is typical, and the tasks are
independent. Use a cheap general-purpose model (see SKILL.md, model guidance).

Typical worker yield (244–274 run, 19 workers): 140 items in 10–25 minutes. They found, for
example, the indexOfNumber/indexOfNonNumber pair swapped, WordFilter.read params rotated, an
X/Z pair swapped, and 289's OldVis pair swapped.

## 3. Verifiers (one per revision, after all workers)

`templates/verifier-prompt.md`. Each verifier:
1. `apply.py REV`: fixes dropped rows, cross-fragment clashes, duplicates, anything still
   unnamed, all in `frag/REV/zz-verify.tsv`;
2. `prune.py` if needed, then `check.py REV WORK/final-REV.tsv`: fixes every TypeScript error a
   name causes;
3. reads all `tasks/*.notes.md` and applies the clear fixes for its revision;
4. reruns until apply is clean and check passes. Returns numbers, fixes and doubts.

## 4. Consistency (after verification)

```sh
python consistency.py A B        # adjacent revisions; writes WORK/cons/A-B-cNN.md
```

It carries A's final names into B with the matcher and lists disagreements. Where the matcher's class pairs between A
and B are unreliable (different lineages or obfuscator generations), pass `--pins` built from B's
final class names: a class pairs with A's class of the same name, the rest stay unpaired (OSRS 1
from 530: 131 pinned, 53 unpaired, ~200 disagreements). Hand
`templates/consistency-prompt.md` to a worker per task. 244–274 had ~50 disagreements per pair:
~70% matcher twin-pairings (both names right), the rest real swaps (hintOffsetX/Z, compass
offsets/lengths, Pix2D drawRect params). Fixes go to `frag/<rev>/zzzz-<task>.tsv`, applied last.
Then rerun apply + check for every revision touched.

## 5. Finish

- Settle what workers report outside their lists. Errors in hand-made references go to the
  user (fix only with consent).
- `python clinit_deps.py REV final-REV.tsv`: review relocated statics whose initialisation order
  can change (format-and-conventions.md, §static initialisation order).
- `python promote.py REV` (copies `final-REV.tsv` to the revision's `mapping.tsv`, `clients/<group>/REV/`).
- Regenerate with the CI script (`python .github/scripts/clients.py decompile` with ZIG/FFMPEG
  set), which decompiles, installs and type-checks every client.
- Record what was done and what is least reliable (junk numbering, invented names) for the next
  session.

## Merging many workers (lessons from 742: 112 workers, names only)

Order: `apply.py` → `families.py` → write the fixes into `frag/REV/zz-verify.tsv` → `apply.py` →
`dropdead.py` → `prune.py` → `check.py` → `clinit_deps.py` → `promote.py`.

- **Conflicts between workers are the main verification work.** apply.py lists keys two fragments
  name differently (the later file name wins, and `t110` sorts before `t12`, so decide explicitly).
  `families.py` finds what it cannot: members of one override family named differently. Pick the
  majority name for the whole family (the base class's name if workers gave several).
- **Two live methods with one name** (collision in prune): rename one (`x2`), never drop either.
  **A dead twin carrying a live copy's name:** unname it with a `-` row. If prune drops a family
  root, find the colliding sibling first (`xb.z` and `xb.d` both `release` cost eight roots).
- **The matcher mis-pairs tables of look-alike classes** (packet tables, enums of constants,
  option classes): in 742 about 60 class pairs were wrong and their members carried the wrong
  names. Tell workers up front that existing names can be wrong and that they may rename a class
  or member outside their list; put the same list in the brief for every wave.
- **Keep `jni` rows out of a names-only job** (strip them from fragments): they bind natives and
  need the native port.
- **Same-simple-name relocation targets** (`Client` and `jagex5/client/Client`) bundle as two
  classes with one export name. List every relocation target by simple name before check.py.
- **A subclass field named like a base-class field** is a TypeScript error (`override`): rename
  the subclass one. `prune.py` drops the subclass name (it checks the class a static is relocated
  to), so the draft still type-checks; the verifier then gives it its own name.
- **Statics with one target and name** (`SpriteLoader.yOffsets` from two workers) and **targets
  with one simple name** (`jagex3/client/Client.x` beside `Client`): `apply.py` lists both under
  duplicate names. Settle them there; prune would only drop both names.
- **Aim for prune dropping nothing** at the end: every name it drops is a collision to settle,
  not a name to lose. Pruning `merged-REV.tsv` before `tasks.py` puts what it drops back into the
  residue, so workers get those items.

Lessons from OSRS 1 (15 workers, names only):
- Workers found ~30 class pairs the matcher (and the pins) got wrong, mostly look-alike config
  and enum classes (NpcType/LocType crossed, EnumType as ParamType, ModeWhat as an image cache),
  and members carried by position across a different opcode layout (ObjType, SeqType, IfType).
  Let workers fix names inside their own classes; collect the cross-class findings for the
  verifier.
- Coordinate pairs (x/z) can be swapped for a whole class by the matcher, and workers then follow
  the draft consistently. Settle axes by how the values index the tile arrays (`[level][x][z]`),
  never by the current names.

## Verification failures and their usual cause

| Symptom | Cause | Fix |
|---|---|---|
| `Duplicate function implementation` | two methods, one name, in one class or override family | `prune.py`, or rename one |
| `X.foo is possibly null / not callable` on a call | a field named like a method (incl. real `iterator()`) | rename the field |
| `does not implement inherited abstract member foo_V` | two methods of a base got one name; lazarus suffixed one in the base only | give them distinct names |
| thousands of parse errors in one file, `static` inside `interface` | a class paired with an interface; statics relocated into it | drop that class pair; never pair class/interface |
| `Class X incorrectly implements interface Y` after dead-code removal | an implementation reachable only through dispatch was dropped | decompiler: `deadcode.rs` spreads kept methods to overrides; report a regression |
| bundler `Unexpected =` | same as the interface case | same |

## Cost model (for the ask before fan-out)

- ~1.2k tokens per residue item end to end (workers + verifiers + consistency), on mixed models.
- 244–274: ~3,200 items → 19 workers + 4 verifiers ≈ 3.8M tokens, ~35 min wall time. Then 6
  consistency workers ≈ 0.9M.
- Estimate a new job from its residue: `tasks.py --kinds class,field,method` (names), then all
  kinds. Multiply by ~1.2k tokens (example: a far revision with ~16k names ≈ 20M tokens, ~50M
  with params/locals). Offer a priority subset first and let the user decide.
