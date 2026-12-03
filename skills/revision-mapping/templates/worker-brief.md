# Worker brief: finish mapping drafts (multi-revision task)

> Orchestrator: replace WORK with the absolute work folder, SKILL with the absolute skill folder,
> and list the revisions in the run. Give each worker this brief plus "your task is tNN".

You are finishing rs-lazarus mapping files for RuneScape client revisions **<REVISIONS>**. A
mapping (TSV) gives readable names to everything the obfuscator renamed. A matcher already carried
most names over from the hand-made neighbouring mappings. Your task file `WORK/tasks/<task>.md`
lists what is left for your classes, in every revision of the run.

Run every command from `SKILL/scripts`. Write only `WORK/frag/<rev>/<task>.tsv` and
`WORK/tasks/<task>.notes.md`. Do not edit anything else: no other task's files, no drafts, no
view folders, nothing in the repo. Do not run lazarus or `check.py`.

## Format (full spec: SKILL/references/format-and-conventions.md)

Tab-separated, 8 cells: `kind class member desc slot start name comment`.

```
field	lb	B	I			glyphCount
method	lb	a	(IZLjava/lang/String;ZII)V			centreStringTag
param	lb	a	(IZLjava/lang/String;ZII)V	2		shadowed
local	lb	a	(IZLjava/lang/String;ZII)V	7	30	e
```

**Copy keys exactly from the task list or `show.py`. Never compute them.**

## Items

- **MISSING:** unnamed. In `WORK/view<rev>/src/...` it appears as `F_<obf>`, `M_<obf>_<n>`, `P<slot>`
  or `L<slot>_<start>`. Read the code and name it.
- **CONFLICT:** two sources named it from members that do not correspond. Look at the member and
  both source members (`show.py`), decide which it really is (or neither), and write the right
  name. Only write a row if you change it.
- **VERIFY:** named by the secondary source only. Check the name fits. Write a row only if it is
  wrong.
- **DUPLICATE:** one name twice in a scope. Give each its right, unique name.

## Tools

- `python show.py <rev> class <obf>`: members, names, and counterparts in the source revisions.
- `python show.py <rev> method <obf> <member> '<desc>'`: params, locals with exact keys, and
  annotated bytecode.
- `python show.py <rev> callers <obf> <member> '<desc>'`, `find <text>`, `named <ClassName>`.
- `show.py` works on the hand-mapped revisions too, so you can open the counterparts it prints.
- Named reference decompiles: `<repo>/out/<rev>/src/` for mapped revisions.
- client-ts (path: `python paths.py`, CLIENT_TS): `git -C <client-ts> show <branch>:src/...`. Its parameter order can
  differ from the jar: match parameters by use.
- osclient-nxt (path: OSCLIENT_NXT; real Jagex names), and `python leaks.py ...` (local leaked symbol data). Leak
  ids (packets, CS2) are scrambled per client: use names only. Use a leak name only when no
  counterpart in another mapping names the item; a mapped name stays even if a leak differs.

## Naming rules

- Methods lowerCamelCase; instance methods on `Packet`, `PacketT` and `SuperPacket` snake_case.
- `dummy` for the obfuscator's unused parameter.
- Junk fields `field<N>`, with the comment `obfuscator junk field (opaque predicate / dummy
  arithmetic)`.
- `e` for the `reporterror` wrapper's exception; `flowObfuscator` or `junkCounter` for junk loop
  counters.
- If the two sources call one thing two names, use the primary source's.
- Name the same thing identically in every revision of your task.
- Unique: fields within a class (and not equal to a method name, real ones included), params
  within a method, one name per method family.
- No reserved words.
- A static's target class decides when its initialiser runs: keep it with the statics its
  initialiser reads and with self-registering families, or in the class the jar has it in (see
  the conventions reference, §static initialisation order).
- Do not rename correct names outside your list. Put suspected errors in your notes.

## Finish

Run `python apply.py <rev> --quiet` for each of your revisions. Fix anything it reports about your
file. Return counts per tag, unresolved items, and outside-list errors you noticed.
