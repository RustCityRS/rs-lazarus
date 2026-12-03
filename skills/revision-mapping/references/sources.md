# Where names and evidence come from

Ranked by how much they settle.

1. **Neighbouring hand-made mappings** (`clients/rs2/225`, `289`, `530`, `647`, and finished drafts).
   Carried over by the matcher. 289 is the better source for 244–274 (they share the on-demand
   system and other classes 225 lacks); 647 is the source for 742.
2. **The jar itself** (`show.py`): what a member reads and writes, what calls it, string
   constants, the `reporterror` wrapper's id string, `getParameter` names, exception messages.
   The truth when everything else disagrees.
3. **Data tables in rs-majula** (checkout at `RS_MAJULA`; `content/<rev>/pack/*.pack`, `<id>=<name>`):
   - `cs2_command.pack` names every CS2 command;
   - other packs (configs, enums, params, varps…) name ids the client decodes;
   - the server code (`../rs-majula/rs-server`) names packets, protocol and login fields per
     revision (cfg flags `before_530`, `before_647`, `since_647`).
4. **client-ts** (a checkout at `CLIENT_TS`; see `paths.py`): a readable hand port with LostCity
   names, one branch per ported revision (`git -C <client-ts> branch -a`).
   - Good for what code does and names of new things.
   - Its parameter order can differ from the jar.
   - Only some revisions have a branch.
   - Read files with `git -C … show <branch>:src/...` and list them with `ls-tree -r --name-only`.
5. **osclient-nxt** (checkout at `OSCLIENT_NXT`): Jagex's later OSRS C++ client rebuilt from symbols, so its
   names are real.
   - `libs/oldscape/{jagex3,rs2lib,clientlib}` is the old-revision package model.
   - `libs/game/runetek5/...` is the 647+ package model (config/<type>, clientoptions, network,
     scene, …).
   - Top-level `libs/{js5,ui,encryption,…}` sit beside `libs/game`.
   - Use it for names of things neither mapping has, and for where classes go. Bodies are
     machine-reconstructed: some files (`FriendPrivacy.h`) are garbled.
6. **Leaked-client symbols** (`data/leaks/`, searched with `scripts/leaks.py`, never fetched).
   - Only for items no other mapping (source 1) names. A mapped name stays even when a leak
     spells it differently.
   - Real Jagex names: the OSRS macOS client's full symbol table, strings and build paths, and the
     NXT client's function list.
   - CS2 command and packet name lists: names only. **Their ids are scrambled per client and per
     revision, so never use them.**
   - OSRS names suit the oldscape lineage (225–530), NXT names the runetek5 lineage (647+, and
     closest for 742).
7. **lazarus's native ports** (`std/csrc/<lib>`, `std/src/natives/<lib>`): the names `jni` rows bind
   to (`sw3d:Worker.drawTile`, …).
8. **OpenRS2 / named-client data**, where the user has it for a revision: gap filling only.
