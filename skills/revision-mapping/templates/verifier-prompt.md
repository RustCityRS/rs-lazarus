# Verifier brief (one per revision, after all workers finished)

> Orchestrator: replace REV, WORK, SKILL. A mid-tier model is fine.

You verify revision **REV**'s draft. All workers are done; their rows are in
`WORK/frag/REV/*.tsv`. Read `SKILL/templates/worker-brief.md` for the format and rules. Your fixes
go ONLY in `WORK/frag/REV/zz-verify.tsv` (applied last; header + full 8-cell rows, real tabs).
Run commands from `SKILL/scripts`.

1. `python apply.py REV`. Fix everything it reports:
   - dropped (invalid) rows: find the intended key with `show.py` and add it correctly;
   - keys two tasks named differently: decide from the code;
   - duplicate names: give each its right unique name;
   - anything still unnamed: name it.

   Rerun until it reports 0 invalid rows, 0 duplicates and nothing unnamed in scope.
2. `python prune.py REV WORK/final-REV.tsv --out WORK/check-input-REV.tsv`, then
   `python check.py REV WORK/check-input-REV.tsv`. Every TypeScript error a name causes must go:
   - duplicate implementations;
   - a field named like a method;
   - "does not implement inherited abstract member X_V": two methods of a base share a name;
   - reserved words.

   Prefer fixing names over pruning them. Repeat until decompile exit 0 and 0 errors.
3. `python clinit_deps.py REV WORK/final-REV.tsv`: review every relocated static whose
   initialisation order can change. Move statics back to their group, or to the class the jar has
   them in, where an initialiser reads statics that now initialise later, or where a
   self-registering family was split. List what you could not settle as doubts.
4. Read every `WORK/tasks/*.notes.md`. Apply the clear fixes for REV, and list the rest as doubts.
5. Rerun 1 and 2. Return the final numbers, your fixes ("key: old -> new (reason)") and your doubts.

If the hand-made reference mapping looks wrong, do not change it. Report it.
