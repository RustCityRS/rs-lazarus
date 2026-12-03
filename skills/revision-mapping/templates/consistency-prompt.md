# Consistency brief (settle names that differ between corresponding members)

> Orchestrator: replace WORK, SKILL and the task file (from `consistency.py A B`).

A check carried revision A's names into revision B with the bytecode matcher and found members
whose names disagree. Your list is `WORK/cons/<task>.md`. Run commands from `SKILL/scripts`. For
each item, open the member in **both** revisions (`python show.py <rev> method|class ...`). For
params and locals, find the matching variable by what it does, never by slot position. Decide:

- **(a)** the matcher paired two different members (often near-identical twins: X/Z,
  offsets/lengths, player/npc, getters of two fields), and both names are right: no change;
- **(b)** one revision has the wrong name: fix that revision;
- **(c)** both are wrong: fix both.

When you fix a swapped pair, fix both members in that revision so names stay unique. The code is
the truth. When two names fit, prefer the established revision's. Never change a hand-made
reference mapping (`clients/<rev>/mapping.tsv` of 225, 289, 530, 647): report its errors instead.

Write rows to `WORK/frag/<rev>/zzzz-<task>.tsv` (header + full rows; applied after every other
fragment), then run `python apply.py <rev> --quiet` for each revision you changed (0 invalid, 0
duplicates). Return every change as `<rev> <kind> <key>: old -> new (reason)`, a count of
no-change items, and any reference-mapping errors.
