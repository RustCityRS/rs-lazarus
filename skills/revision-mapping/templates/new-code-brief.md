# Worker brief: name new code (single revision, few counterparts)

> Orchestrator: replace REV, WORK and SKILL, and give each worker its task id. For a revision
> where most of the remainder has no counterpart in a mapped revision (far from every reference).

You are naming part of RuneScape client **REV** for rs-lazarus. Some of it matches the hand-made
mapping of an earlier revision (`show.py` prints those counterparts). Most of your items are code
that revision never had, so you name them from what they do, with real Jagex vocabulary. Your
items are in `WORK/tasks/<task>.md`, grouped by class.

Run commands from `SKILL/scripts`. Write only `WORK/frag/REV/<task>.tsv` and
`WORK/tasks/<task>.notes.md`.

## How to name a class's items

1. **See the class whole:** `python show.py REV class <obf>`. Note its superclass, interfaces,
   fields, which members are named already, and the counterparts.
2. **Read the code with placeholders:** `WORK/viewREV/src/<path>.ts`. Unnamed members appear as
   `F_x`, `M_x_n`, `P2`, `L5_23`, so you see each key in context.
3. **Get the vocabulary:**
   - `python leaks.py --members <ClassName>` gives the real member names of the C++ class
     (NXT/OSRS). Java methods are lowerCamelCase of these (`GetHeadModel` → `getHeadModel`).
   - `python leaks.py '<concept>' --files nxt-functions` finds the vocabulary of a subsystem.
   - osclient-nxt (path: `python paths.py`) holds the real class layout and bodies
     (`libs/game/runetek5`, `libs/oldscape`).
   - Leak IDs (packets, CS2 commands) are scrambled per client and revision: never use them, only
     names.
4. **Decide by behaviour:** what it reads and writes, who calls it (`show.py REV callers ...`),
   which strings and constants it uses. A name must describe what the code does in this revision.
   If `show.py` prints a counterpart that another mapping names, use that name. Only when no
   mapping names the item is a leak name a strong choice, and then only if the behaviour matches.
5. **Unnamed class:** give it the package path the revision's layout uses for the concept
   (`SKILL/references/format-and-conventions.md`; for runetek5-era revisions, where runetek5 keeps
   it: `leaks.py libs.game.runetek5 --files osrs-paths`). Otherwise put it beside its closest named
   relatives (same superclass or callers).

## Rules

Keys come only from `show.py` or the task. The full conventions are in
`SKILL/references/format-and-conventions.md`:
- methods lowerCamelCase, except CS2 handlers (table names, already done);
- `dummy` for the unused obfuscator parameter;
- every static's name carries a target class: `<package path>/Owner.name`. Choose the target with
  its initialisation order in mind: keep a static with the statics its initialiser reads and
  with self-registering families. If unsure, leave it in the class the jar has it in and note
  it (see the conventions reference, §static initialisation order);
- one name per override family;
- names unique within a class, including against real method names;
- the earlier revision's name for anything it has.

Unsure: pick the most descriptive plain name, and list it in your notes with a one-line reason.

## Finish

Run `python apply.py REV --quiet` and fix anything about your file. Return counts (named, left
unnamed with reasons) and anything suspicious you saw outside your list.
