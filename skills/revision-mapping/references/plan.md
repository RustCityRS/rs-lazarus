# Plan: mapping a revision (any revision)

Use this to plan any mapping job: a new revision, several at once, or the rest of a partial
mapping. `<T>` is the target revision, and `<S>`, `<S2>` are mapped revisions to carry names from.
Commands run from `scripts/`; file names without a folder resolve inside WORK.

## 0. Classify the job (minutes, no model tokens)

```
python paths.py                         # tools and checkouts present? set ZIG etc. if not
python dump.py <T> <S> <S2>
python skeleton.py <T>                  # how big: classes, fields, methods, applet params
python uncalled.py <T> <S>              # does <T>'s obfuscator keep uncalled originals?
```

If `<T>` already has a mapping, measure what is left:
`python merge.py <T> --primary file:../../../clients/<group>/<T>/mapping.tsv` (the residue counts are
printed and written to `residue-<T>.json`).

Then place the job in one of three scenarios:

| Scenario | Signs | Expect |
|---|---|---|
| **S1: near** | a hand-made mapping within ~70 revisions, same obfuscator generation (same name length, no method copies, no field multipliers) | the matcher names 90–95%. One worker wave. If several new revisions sit between the same references, map them together, grouped by class identity |
| **S2: far / new generation** | the nearest mapping is ~100 revisions away, or `uncalled.py` shows thousands of uncalled methods, 3-letter names, field multipliers | ~70% of classes, ~20–30% of methods carry over. Most of the rest is new code: name it by behaviour, in subsystem waves |
| **S3: partial** | a draft already exists | use the draft as the base (`--primary file:...`), add a fresh match as secondary, and work on the residue only |

**Choosing sources.** Match from every candidate (`match.py <S> <T>`, one per candidate,
concurrently if you can) and keep the one that matches more. Closer is not always better: a
source that shares a subsystem with the target beats a closer one that lacks it. With two good
sources, use both (primary + secondary). Also match the secondary into the primary
(`match.py <S2> <S> --out same-<S2>-<S>`) so `merge.py --same` can tell renames from mismatches.

## 1. Deterministic recovery (orchestrator, no worker tokens)

1. **Validate the matcher** on two hand-mapped revisions with a gap like yours (`match.py`, then
   `score.py`). Tune before trusting it.
2. **Carry names over:** `match.py` for each source, `merge.py <T> --primary ... [--secondary ...
   --same ...]`, `prune.py <T> merged-<T>.tsv`, `check.py <T> merged-<T>.tsv`. The gate must pass
   before anything else.
3. **Name machinery from data, joined on `<T>`'s own ids:**
   - CS2: `cs2names.py <T> <command table> cs2-<T>.tsv --handler-target <class path>
     --command-class <class path>` (paths per the revision's layout).
   - Protocol classes (per-id instances with sizes), config decoders' opcode switches, and any
     other per-id class whose ids a table names: find the switch or the `new X(id, ...)` calls in
     `<clinit>`, check that the multiplier cancels, then join by id.
   - Put each result in its own fragment `frag/<T>/zz-data-<what>.tsv`, or merge it into the
     draft.
   - **Never use ids from the leaked lists or from another revision: packet and CS2 ids are
     scrambled in every client and revision.** Names and spellings can come from anywhere.
4. **Vocabulary for the workers:** for each named class, `leaks.py --members <Class>`. It is only
   for items no other mapping names: a name carried over from a mapping is never replaced by a
   leak name. Save the lists under WORK so workers can read them instead of searching.
5. **Override families:** a name on one member of a family names the whole family when lazarus
   emits it. Keep a family inside one task when splitting.
6. **Re-measure:** `merge.py`, `tasks.py <T> --kinds class,field,method` (names first), and
   `--only <prefix,...>` per subsystem for the counts.

## 2. Agree the scope with the user (always ask before fanning out)

Show:
- what is named;
- what is left, per subsystem;
- the cost, at ~1.2k tokens per item end to end with workers on a cheap general model;
- the proposed waves.

Offer three options: everything, priority waves first, or stop at the draft. Recommend the model
split from SKILL.md.

## 3. Worker waves

Pick the order from what the user is trying to achieve. The default order:

1. Whatever the user is working on (e.g. the draw path, `toolkit`, `dash3d`, `graphics`, `scene`,
   when the goal is fewer awaits in draw calls).
2. `Client`, the game loop, login, packet handlers (protocol names from step 1.3 help).
3. The script runtime: interpreter state, script class, handler bodies.
4. io, cache/js5, network.
5. UI/interfaces, config types.
6. Audio, media, util, the rest.
7. Optional: params and locals for everything above (usually 3–4× the name count).

Per wave:

```
python view.py <T>
python check.py <T> view-<T>.tsv --out view<T>
python tasks.py <T> [<T2> ...] --cap 140 --kinds class,field,method --only <prefixes>
```

1. Launch workers with `templates/worker-brief.md` (S1, several revisions) or
   `templates/new-code-brief.md` (S2/S3), 10–16 at a time.
2. Then one verifier per revision (`templates/verifier-prompt.md`).
3. Then `apply.py`, `prune.py`, `check.py`, and report.

## 4. Consistency

- S1: `consistency.py` for each adjacent pair of new revisions, and from each hand-made neighbour
  into its nearest new revision.
- S2/S3: from the source into the target.

Settle with `templates/consistency-prompt.md`. Report any error found in a hand-made mapping; do
not fix it silently.

## 5. Async and `sync`

Once names exist (`references/async-sync.md`). Do this for every revision, even when its neighbours
have no `sync` rows: their having none says nothing about this one.
1. `check.py ... --async-report`, then `seedblame.py`.
2. Classify the big seeds, test the candidate rows, and keep only those with a reason that holds.
3. Report the async count, whether the draw path awaits, and each seed's class (must stay async,
   or a `sync` row and why), also when no row is needed.

## 6. Natives

If `<T>`'s native API differs from what `std/csrc/<lib>` implements (more natives in the classes
that declare them), `jni` rows need the native port first. Plan it as its own project.

## 7. Finish

1. `python clinit_deps.py <T> final-<T>.tsv`: review relocated statics whose initialisation
   order can change; for side effects, compare a reference build (`strip_targets.py`).
2. `python promote.py <T>` (copies `final-<T>.tsv` to `clients/<group>/<T>/mapping.tsv`).
3. Regenerate every client with the repo's CI script.
4. Record what was done, what is least reliable (invented names, junk numbering), and what is
   open, wherever your environment keeps notes between sessions.
5. Commit only when asked.

## Worked examples (for calibration, not part of the procedure)

**S1: four new revisions between two references.** 244, 245.2, 254 and 274, between hand-made 225
and 289.
- 289 matched better than 225 for all four (they share the on-demand system 225 lacks), so 289
  was primary and 225 secondary.
- The matcher plus merge named ~95%: about 3,200 items left over four revisions.
- 19 workers grouped by class across all four (≈3.8M tokens, ~35 min), then 4 verifiers, then
  6 consistency workers (~240 disagreements, 52 real fixes).
- Every revision ended complete at 0 errors. Workers also found an error in hand-made 289
  (OldVis pair swapped), which was reported, then fixed with consent.

**S2/S3: a revision 95 revisions past its reference.** 742, from 647.
- Its obfuscator keeps an uncalled original beside every method (13,038 uncalled methods), uses
  3-letter names and multiplies field values. The matcher needed the dead-method exclusion,
  constant normalisation and instance-only class features.
- Result: 761 class pairs, ~2,300 methods. The CS2 table named 1,044 command constants and
  ~1,044 handlers.
- The draft stopped at 866 classes, ~4,500 fields and ~2,850 methods, at 0 errors, with 6 `sync`
  rows (async 1,710 → 694).
- Left: ~16k names (195 classes, ~6.3k fields, ~9.3k methods) plus ~53k params/locals. That is
  112 name-only tasks (29 for the draw path), roughly 14M tokens for the names on cheap workers.
