---
name: revision-mapping
description: Build, extend, fix or reorganise rs-lazarus mapping files (e.g. clients/rs2/225/mapping.tsv or clients/rs2/beta/186/mapping.tsv), the TSVs that give an obfuscated RuneScape client revision readable class/field/method/parameter/local names. Works for any revision. Covers carrying names from already-mapped revisions with a bytecode matcher, naming special machinery from data tables (CS2 command tables, per-id classes), fanning the remaining work out to parallel worker agents, verifying with decompile + type-check, cross-revision consistency, static initialisation order when relocating statics, auditing both `sync` and `maybe_async` methods, package layout moves, and real Jagex names from the leaked-client symbol data stored in the skill. Use whenever asked to map or name a client revision, finish or check a mapping, fix mapping-caused TypeScript errors, move classes between packages, or reduce async/awaits in a decompiled client.
---

# Revision mapping

A mapping names everything the obfuscator renamed in one client revision: classes (with package
paths), fields, methods, parameters, local variables, plus `jni`, `sync`, `maybe_async` and `applet` rows. The
decompiler (`lazarus decompile ... -m mapping.tsv`) applies it. This skill is the playbook and the
tooling for doing that for any revision. It works with any agent that can run shell commands and
Python, on any OS where rs-lazarus builds.

Read in this order:
1. this file;
2. `references/format-and-conventions.md` (what a correct mapping looks like);
3. `references/plan.md` (how to plan the job you have);
4. the reference for the phase you are in.

## Model and cost guidance

The work splits into a small amount of judgement and a large amount of volume. Match the model to
each part. Tell the user this up front and let them pick models before you fan anything out:

- **Orchestrator (one session):** use a strong model. It plans, tunes the matcher, reads the
  verification output, judges conflicts, reviews static initialisation order, and records the
  reasons for `sync` and `maybe_async` rows.
- **Naming workers (dozens of sessions):** a cheaper, general-purpose model is enough, and often
  just as good. Each item is local: read a method, look at its counterpart, choose a name. Volume
  dominates the cost: ~1.2k tokens per remaining item, all-inclusive.
- **Verifiers and consistency checkers:** a mid-tier model works. They run scripts, read
  TypeScript errors and fix collisions.
- **Deterministic steps** (dumping, matching, merging, pruning, checking) cost no model tokens.
  Always do them first, and only fan out what they cannot settle.

If your platform lets you set the model per worker, set it per role. Otherwise suggest the user
switch their default model to a cheaper general one before a large fan-out, and switch back for
verification and the async audit.

## Ground rules

- Do exactly what was asked. Commit, push or deploy only when told to. No unrequested backups.
- The hand-made mappings in `clients/` are the reference, but they can be wrong. Decide by the
  code. When a reference is wrong, report it; change it only if the user agrees.
- Keys (`class`, `member`, `desc`, `slot`, `start`) are always copied from `show.py`, never
  computed by hand. `apply.py` rejects keys that do not exist.
- Others may be editing the repo at the same time. Check `git status` first, never revert what
  you did not write, and keep decompiler edits small and in their own modules where possible.
- Regenerate `out/` only with a current binary (build lazarus first), and never while another
  regeneration runs.
- Every change ends with the gate: `check.py` = decompile exit 0 and 0 TypeScript errors.
- Run every phase for every revision. Audit both `sync` and `maybe_async` against the target's
  own code, including rows carried from neighbouring revisions. Report the findings for each
  even when the audit yields zero rows.

## Setup

1. Build lazarus: `cargo build --release` in the repo.
2. Install the runtime's packages: `bun install` in `std/`.
3. Make zig (for the WASM kernels) findable: on PATH, or set the environment variable `ZIG` to the
   zig executable. `FFMPEG` likewise, only for full regenerations with a soundfont.
4. Run every script from `scripts/`, with Python 3.10+.
5. Run `python paths.py` first. It shows what was found: repo, work folder, clients, tools, and
   the optional reference checkouts.

Work files live in `WORK`, by default `target/mapping-work/` inside the repo (git-ignored).
Override it with the environment variable `WORK`; `REPO` likewise. Every path argument that is
not an existing path resolves inside WORK, so commands stay the same on every OS and shell
(`python check.py 274 merged-274.tsv`).

## The pipeline

| Phase | What | Tools | Reference |
|---|---|---|---|
| 0 | Size and classify the job | `paths.py`, `dump.py`, `skeleton.py`, `uncalled.py` | `plan.md` |
| 1 | Pick sources: match from every candidate and keep the better | `match.py` | `plan.md`, `matcher.md` |
| 2 | Carry names over, validated on two hand-mapped revisions | `match.py`, `score.py`, `agree.py` | `matcher.md` |
| 3 | Name special machinery from data (CS2 commands, per-id classes) | `cs2names.py` | `matcher.md` §special |
| 4 | Merge drafts, prune collisions, extract the residue | `merge.py`, `prune.py` | `fan-out.md` |
| 5 | Fan the residue out to workers | `view.py`, `check.py`, `tasks.py`, `show.py`, `apply.py`, `templates/` | `fan-out.md` |
| 6 | Verify each revision: apply, prune, decompile, type-check, fix | `apply.py`, `prune.py`, `check.py` | `fan-out.md` |
| 7 | Static initialisation order of relocated statics | `clinit_deps.py`, `strip_targets.py` | `format-and-conventions.md` §statics |
| 8 | Cross-revision consistency (twins swapped in one revision) | `consistency.py` | `fan-out.md` |
| 9 | Audit blocking seeds for `sync` and hot static or independent instance methods for `maybe_async` | `check.py --async-report`, `seedblame.py`, `show.py` | `async-sync.md` |
| 10 | Install, layout moves, regenerate every client | `promote.py`, `restructure.py`, the repo's CI script | `format-and-conventions.md` |

Phases 0–4 are deterministic and cheap: do them yourself, then stop and show the numbers before
phase 5, which is the expensive one. Ask the user how far to go (everything / a priority subsystem
first / stop at the draft) with a cost estimate. `references/plan.md` gives the full procedure by
scenario: a revision near mapped ones, a far revision or new obfuscator generation, or a partial
mapping.

### Quick start: a new revision `T` next to mapped revisions `A` (primary) and `B`

```
python dump.py T A B
python match.py A T
python match.py B T
python match.py B A --out same-B-A
python merge.py T --primary A --secondary B --same same-B-A.match.json
python prune.py T merged-T.tsv
python check.py T merged-T.tsv
python view.py T
python check.py T view-T.tsv --out viewT
python tasks.py T --cap 140
    (fan out the tasks: references/fan-out.md)
python apply.py T
python prune.py T final-T.tsv
python check.py T final-T.tsv
python consistency.py A T
    (settle with templates/consistency-prompt.md, then apply, prune and check again)
python clinit_deps.py T final-T.tsv
python check.py T final-T.tsv --async-report async-T.txt
python seedblame.py async-T.txt 25
    (follow references/async-sync.md to review blocking seeds and frequently called methods)
    (apply any sync and maybe_async rows, rerun check.py, and inspect the generated methods)
python promote.py T
```

Run the matches concurrently if your environment allows; a far match takes minutes. `check.py`
must reach 0 errors before the fan-out and before `promote.py`. Regenerate `out/` afterwards.

## Real names from leaked clients (stored in the skill)

`data/leaks/` holds symbol data from Jagex clients that leaked with full symbols, compressed:
- the OSRS macOS client's demangled and mangled symbol tables, strings, and build paths;
- the NXT client's function list;
- two CS2 command-name lists and the client/server packet-name lists.

**Leaks fill gaps only.** Use a leak name only for an item no other mapping names: not a name the
matcher carried over, and not a counterpart's name in a hand-made mapping or finished draft
(`show.py` prints the counterparts). Where a mapping already names an item, keep that name even
when a leak spells it differently; never rename a mapped item to match the leaks.

**Use the local copies only. Never fetch anything from the internet for this.** Search them with
`scripts/leaks.py`:

```
python leaks.py --members PlayerModel             # real member names of a class (camelCase them)
python leaks.py Camera --files nxt-functions      # a subsystem's vocabulary
python leaks.py "Too many npcs" --files osrs-strings
python leaks.py "libs.game.runetek5" --files osrs-paths    # the real folder layout
```

**Packet opcodes and CS2 command ids are scrambled in every client and every revision.** The ids
in the leaked lists never apply to the revision you are mapping: never join on them. Take names
(and spellings) from the leaks, and take ids from the revision's own code (its dispatcher switch
and its per-id classes' constructors) and its own data tables. Details: `data/leaks/README.md`.

## Decision points

- **Low coverage after matching?** Check whether the target's obfuscator keeps uncalled originals
  (`uncalled.py`). They must stay out of matching and naming: the matcher excludes them, and
  lazarus's dead-code pass drops them from the output.
- **Class pairs look wrong** (a source's subsystem the target lacks, weak scores, a different
  obfuscator generation)? Settle them by field types and member votes and rerun with `--pins`
  (`matcher.md` §pins).
- **Matcher accuracy is unknown?** Run it between two hand-mapped revisions with a similar gap and
  score it (`score.py`) before trusting it on a new one.
- **Many conflicts?** Most are the two hand-made mappings using different names for one thing.
  `merge.py --same` auto-resolves those, so only real mismatches reach workers.
- **Huge single unit (e.g. a giant packet handler)?** `tasks.py` splits by method, then by
  adjacent-revision pairs.
- **Names differ between adjacent revisions after workers finish?** Run `consistency.py`. Most
  differences are matcher pairings of twins (both right). The rest are one-sided swaps.
- **TypeScript errors after a merge?** They are almost always collisions: `prune.py`.
  - A static relocated into an interface means a class was paired with an interface.
  - "Does not implement inherited abstract member X_V" means two methods of a base share a name.
  - See `fan-out.md` §verification.
- **Relocating statics?** Review `clinit_deps.py`. A static's initialiser moves with it, and its
  initialisation order can change (see Pitfalls).

## Pitfalls

- **Static initialisation order.** A relocation row moves a static *and its initialiser* into the
  target class's initialisation, so it can run earlier or later than in the jar.
  - Constants do not care.
  - It matters when the initialiser reads other statics (it may see 0/null or a newer value), or
    constructs objects or calls methods that touch statics. An example is instances registering
    themselves in a static list, where the order of construction *is* their identity
    (protocol/command/type ids by counter or append, a shared Random or counter).
  - Keep such a static with its group (the same target as what it reads and what reads it), or
    leave it where the jar has it.
  - Review `clinit_deps.py` before promoting. For anything with side effects, compare startup
    values against a build without relocations (`strip_targets.py`, lazarus `--no-unscatter`),
    forcing lazy `$clinit()`s first.
- Shell heredocs and quoting mangle backslashes in inline code. Write scripts to files.
- Pass paths in your OS's native form. A Python for one platform may not understand another
  shell's path style (e.g. MSYS `/c/...` on Windows). TSV tabs must be real tabs.
- Obfuscated names run up to **three** letters in later clients (`nea`, `akl`). Real short names
  exist (`run`, `get`).
- Parameter order changes between builds. Match parameters by how they are used, never by
  position. The obfuscator's `reporterror` wrapper loads parameters in declaration order, so it
  is positional noise.
- A local's `start` is the offset after its web's first store (0 = entry value). Webs come from
  lazarus itself (`jardump`), so keys match the decompiler exactly.
- Some obfuscator generations multiply field values by per-build constants (`x * -1598334121`).
  Normalise large constants when comparing code.
- Never pair a class with an interface. Pin real-named classes only if the target has them.
- Scattered statics: from the 4xx era on, the obfuscator moves statics into unrelated classes.
  Every named static then needs a target (`Target/Class.name`), which keeps lazarus's heuristic
  unscatter pass off. Class identity comes from instance members.
- CS2 command handlers keep their table names verbatim (e.g. `if_settext` and `PushConstantString`).
  Instance methods on `Packet`, `PacketT` and `SuperPacket` use snake_case. Their static methods use lowerCamelCase.
  Other mapped methods use lowerCamelCase.
- A fragment row only changes what it names. Shared fix-up files start with `zz` (applied last).

## Files

- `scripts/common.py`: paths (REPO, WORK, optional checkouts, a revision's client folder in any
  group via `client_dir`), path resolution and TSV helpers.
- `scripts/paths.py`: what was found where; run it first.
- `scripts/dump.py`: jar to JSON via `tools/jardump` (lazarus's own classfile and local-web code).
- `scripts/skeleton.py`: `lazarus init-mapping` (Fernflower defaults and detected applet params).
- `scripts/uncalled.py`: how much of a jar is uncalled obfuscator leftovers.
- `scripts/matcher.py`, `scripts/match.py`: the cross-revision matcher and its wrapper (`--pins`
  settles class pairs by hand).
- `scripts/deadcode.py`: the methods lazarus leaves out as never called (its own rules), used by
  the matcher and every script that skips dead code.
- `scripts/score.py`, `scripts/agree.py`: score a draft against a known mapping; compare two drafts.
- `scripts/cs2names.py`: CS2 commands from a command table (finds the dispatcher itself).
- `scripts/merge.py`: primary (a source or `file:PATH`) + secondary drafts, giving `merged-REV.tsv`
  and `residue-REV.json`.
- `scripts/prune.py`: drop name collisions.
- `scripts/view.py`: placeholder names (`F_x`, `M_x_n`, `P2`, `L5_23`) that make keys visible in the TypeScript.
- `scripts/tasks.py`: residue to worker tasks (`--only` subsystem, `--kinds` names/variables).
- `scripts/show.py`: inspect classes and methods with names, counterparts, local keys, callers and annotated bytecode.
- `scripts/apply.py`: merged draft + fragments, giving `final-REV.tsv`, with validation. A field or
  method row whose name cell is `-` removes that name (for a name a draft put on a dead twin).
- `scripts/families.py`: override families whose members carry different names (apply.py cannot see
  these: different keys). Run it after apply; fix each family to one name in `zz-verify.tsv`.
- `scripts/dropdead.py`: drop names of never-called methods before prune (they only cause collisions).
- `scripts/check.py`: decompile + type-check (+ optional async report). The gate.
- `scripts/clinit_deps.py`: relocated statics whose initialisation order can change.
- `scripts/strip_targets.py`: a no-relocation copy of a mapping, for reference builds.
- `scripts/seedblame.py`: which blocking seeds make how many methods async.
- `scripts/consistency.py`: adjacent-revision disagreements to settle.
- `scripts/promote.py`: install a finished draft as the revision's `mapping.tsv` (`clients/<game>/REV/`, `clients/<game>/beta/REV/`).
- `scripts/restructure.py`: package/class path moves, including relocation targets.
- `scripts/empty_classes.py`: empty generated classes nothing uses (a decompiler bug if any).
- `scripts/leaks.py`: search the stored leaked-client symbols (names only; their ids are scrambled).
- `data/leaks/`: the leaked symbol data and its README.
- `templates/`: worker (multi-revision), new-code (single revision), verifier and consistency
  briefs to hand to agents.
- `references/`:
  - `plan.md`: the plan for any job;
  - `format-and-conventions.md`: format and conventions, incl. statics and initialisation order;
  - `matcher.md`: matcher internals and lessons;
  - `fan-out.md`: workers, verifiers, consistency;
  - `async-sync.md` covers the `sync` and `maybe_async` audits.
  - `sources.md`: where names come from.
