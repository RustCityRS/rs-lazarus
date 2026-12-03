# Leaked-client symbol data

Real Jagex names from clients that leaked with full symbols. They are stored here so no agent ever
needs to fetch them: **do not download anything, use these local copies.** Search them with
`scripts/leaks.py`, which reads the `.gz` files in place.

| File | What it holds |
|---|---|
| `osrs-symbols-table-demangled.txt.gz` | OSRS macOS client (osclient, build OS1669): every function symbol, demangled, by address. Namespaces `jag::`, `jag::game::`, `jag::ui::` … |
| `osrs-symbols-table.txt.gz` | the same table, mangled (Itanium C++ ABI) |
| `osrs-symbols.txt.gz` | the same symbols grouped by namespace and class |
| `osrs-constants.txt` | the external/undefined symbols it links (system APIs) |
| `osrs-strings.txt.gz` | its string literals by section and address (logs, asserts, file names) |
| `osrs-paths.txt` | its build's source and object paths: the real library layout (`libs.game.runetek5`, …) |
| `nxt-functions.txt.gz` | RS3 NXT client: `Class::Method(args)` for the whole C++ client |
| `nxt-cs2names.txt`, `nxt-cs2names-2.txt` | two clients' CS2 command names (`id: name`) |
| `nxt-clientmessages.txt`, `nxt-servermessages.txt` | client→server and server→client packet names (`id: name`) |

These are the same symbols osclient-nxt (checkout at `OSCLIENT_NXT`) was reconstructed from, plus the NXT
client's function names, which osclient-nxt does not have.

## IDs are scrambled: use names only

Packet opcodes and CS2 command ids are **scrambled in every client and every revision**. The
numbers in `nxt-cs2names*.txt` and `nxt-*messages.txt` belong to the clients they came from and
never to yours. Never join on them. Use these files for:
- the spelling of a name you already identified by behaviour (e.g. a handler that sets an
  interface's text is `if_settext`);
- checking that a name exists at all (do not invent a command or packet name the files lack,
  unless the revision is older than both and the concept clearly differs);
- discovering the vocabulary of a subsystem (`leaks.py '^.*(Camera|Cam2)' --files nxt-functions`).

Your revision's real ids come from its own code (the dispatcher's switch, the protocol classes'
constructors) and its own tables (rs-majula `content/<rev>/pack/*.pack`).

## How to use them for naming

Only for items no other mapping names. A name the matcher carried over, or a counterpart's name
in a hand-made mapping or finished draft, stays even when the leaks spell it differently.

- **A C++ class's member names** (camelCase them for Java methods):
  `python leaks.py --members PlayerModel`, `--members ClientScriptOpCode`.
- **Where a class goes:** `python leaks.py 'libs\.game\.runetek5' --files osrs-paths`, plus the
  folder tree in osclient-nxt.
- **Log and assert strings** tie Java string constants to C++ functions:
  `python leaks.py 'Too many npcs' --files osrs-strings`.
- **Era:** OSRS (oldscape lineage) names fit 225–530; NXT/runetek5 names fit 647+ (and are
  the closest for revisions after 647).
