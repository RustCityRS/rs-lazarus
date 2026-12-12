# Mapping format and conventions

The authoritative format spec is the module doc of `crates/lazarus-mapping/src/tsv.rs`. This is
what you need day to day, plus every convention the project has settled on.

## Rows

Header: `kind class member desc slot start name comment` (tab-separated, 8 cells).

| kind | key cells | name cell |
|---|---|---|
| `class` | class | package path, e.g. `jagex5/game/config/loctype/LocType` |
| `field` | class member desc | name, or `Target/Class.name` to relocate a static |
| `method` | class member desc | same, `<clinit>` named `<clinit>` |
| `param` | class member desc slot | name |
| `local` | class member desc slot start | name |
| `jni` | class member desc | `lib:Class.native`, `lib:name(desc)` (callback), `lib:name:desc` (field) |
| `sync` | class member desc | empty; `comment` says why the method may skip the wait |
| `maybe_async` | class member desc | empty for a static or independent instance method with both immediate and blocking paths |
| `applet` | -- | `param` or `param=value`; comment documents it (goes to dist/jav_config.ws + README) |

- `class/member/desc` are the revision's obfuscated names and JVM descriptor.
- `slot`: JVM local slot (`this` = 0 in instance methods; long/double take two).
- `start`: the byte offset just after the first store of the variable's def-use web, or 0 for
  the value present at entry. One slot can hold several variables; `start` tells them apart.
  Never compute it by hand. `show.py method` prints every web as `slot start name`.
- `comment` is free text (escaped `\t \n \r \\`), used for provenance and junk notes.
- A member row needs a class row for its class; a param or local row needs its method row.

## Naming conventions

- **Methods:** lowerCamelCase.
  - Use snake_case for instance methods on `Packet`, `PacketT` and `SuperPacket` in every revision
    (e.g. `g2_alt3` and `g_bit_start`). Static methods, including relocated ones, use lowerCamelCase.
    Generated constructor helpers follow the decompiler's standard naming.
  - Exceptions: names the jar keeps (JDK overrides, natives), and CS2 command handlers, which keep
    the command table's spelling verbatim (`if_settext`, `cc_getmodelangle_y`, `op2125`; core
    instructions are PascalCase in the table, e.g. `PushConstantString`).
  - Disambiguating suffixes are fine (`init2`, `drawShape_mc`).
  - A moved static must not share a name with another method in its *original* class or its
    ancestors: lazarus resolves names there and adds a suffix, which can break overrides.
- **Fields, params, locals:** as the reference mappings do (camelCase; constants UPPER_SNAKE; the
  command class's constants UPPER_SNAKE).
- **Obfuscator artefacts:**
  - the unused extra parameter is `dummy` (a second one `dummy2`);
  - opaque-predicate fields are `field<N>` with comment `obfuscator junk field (opaque predicate /
    dummy arithmetic)` (the number is arbitrary, unique per class);
  - the obfuscator's loop counters are `flowObfuscator`, or `junkCounter` when taken;
  - the `reporterror` wrapper's exception local is `e`.
- **When two references disagree:** if two hand-made mappings call one thing two names, use the
  primary source's (for 244–274 that was 289, the newer hand-made work). For a revision past the
  last hand-made one, use the nearest mapped revision's name for anything it has.
- **Same thing, same name:** in consecutive builds, name the same thing identically in every
  revision.
- **Unique names in scope:** fields within a class (and distinct from method names, including
  real ones like `iterator`), params within a method, and one name per method across an
  override family. No TS/JS reserved words.

## Package layout by era

All moves are mapping-only (`restructure.py`). Nothing else in the repo depends on class paths.

**225–289 (oldscape lineage)**, root `jagex3/` (osclient-nxt `libs/oldscape`):
- oldscape's `rs2lib/` and `clientlib/` live **inside** `jagex3/`: `jagex3/configdecoder/LocType`,
  `jagex3/gameshell/GameShell`, `jagex3/input/MouseTracking`, `jagex3/movement/CollisionMap`,
  `jagex3/util/IfType`.
- `jagex3/client/ClientStream` (all revisions 225–647 keep ClientStream under `client/`).
- `jagex3/io/Protocol` (was `shared/prot`).

**530** (also `jagex4/` for its HD renderer: `jagex4/gl`, `jagex4/dash3d`, `jagex4/client`):
- everything above, plus oldscape rs2lib folders where they exist: `jagex3/social/friendschat/`
  (FriendChatUser, FriendChatChannel), `jagex3/stockmarket/StockPlayerOffer`,
  `jagex3/worldmap/` (MapArea, SubArea, MapElementInstance, WorldMapLabels, WorldMapFont, WorldMap),
  `jagex3/util/` also holds PlayerModel and ServerActiveProperties (oldscape `ServerActive`),
  `jagex3/constants/LocShape`;
- folders named like a runetek5 top-level folder go under `jagex3/game/` (`game/audio`,
  `game/movement`, `game/script`); `jagex3/midi2/` holds the MIDI2 classes (`EnvelopeSet`,
  `MidiFile`, `MidiManager`, `MidiMixer`, `MidiNote`, `MidiParser`, `MidiPlayer`, `Patch`)
  beside `jagex3/sound/`; Isaac lives in `jagex3/encryption/`; `js5/` and `ui/` stay at the root,
  beside `game/` (like osclient-nxt `libs/js5`, `libs/ui` beside `libs/game`).

**647 and later (runetek5)**, root `jagex5/`, following osclient-nxt `libs/game/runetek5` rather
than oldscape:
- `jagex5/game/` holds every folder runetek5 has:
  - `config/<x>type/` per runetek5's config folders: loctype, npctype (+ NpcTypeCustomisation),
    objtype, seqtype, effectanimtype (SpotType), flotype, flutype, meltype, idktype, invtype,
    lighttype, msitype, paramtype, questtype, structtype, skyboxtype (+ SkyboxSphereType), enumtype,
    cursortype, hitmarktype, bastype, quickchatcattype, quickchatphrasetype (+ QuickChatPhrase and
    the command decoders), vartype (varp/varc/varclan…), vartype/bit, defaults (*Defaults), iftype
    (IfType);
  - `clientoptions/` (ClientOptions, Option) and `clientoptions/options/` (each *ClientOption);
  - `network/protocol/` (ClientProt, ServerProt, LoginProt, ZoneProt, Protocol);
  - `compression/huffman/` (Huffman, WordPack);
  - `scene/` (StaticPointLight) and `scene/worldmap/` (WorldMap*, MapArea, SubArea,
    StaticMapElements, MapElementInstance);
  - `audio/` (`BgSound`, `QueuedSoundEffect`, `AreaSoundManager`, `AudioEngine`);
  - `movement/` (CollisionMap, was ClipMap; RouteFinding), `load/` (the loading screen, was
    `title/`), `fullscreen/`, `player/` (PlayerModel), `inventories/` (ClientInvCache), `script/`;
  - ChatLine/ChatHistory sit directly in `game/`.
- `jagex5/encryption/` holds Isaac and Whirlpool (user, 2026-12-03);
- `jagex5/game/compression/` holds BZip2State and BZip2Decompressor beside `huffman/` and `lzma/`
  (in 530: `jagex3/game/compression/`, with BZip2State and BZip2DecompressorStatics) (user, 2026-12-03);
- `jagex3/sound/` and `jagex3/midi2/` hold the RuneTek 3 sound and MIDI2 engines in revisions
  that still use them (647, 742), matching `osclient-nxt` `libs/oldscape/jagex3/{sound,midi2}`;
  revisions that replaced them with the new audio library (910+) use
  `jagex5/audio/{api,backend,stream,vorbis}` (user, 2026-12-05);
- `jagex5/encryption/Isaac`; `jagex5/social/{clanchat,friendschat}/` (clan classes and their delta
  entries; FriendChatUser/Channel, PrivateChatMode = oldscape FriendPrivacy), and
  `social/FriendEventNode`; `jagex5/stockmarket/`; `jagex5/util/` (incl. ServerActiveProperties);
  `jagex4/gl/noise/` (the noise classes, like 530's).
- Kept as they were: dash3d, toolkit (incl. toolkit/gl), statics, client, io, js5, ui.
- Class names stay unless asked (`SpotType` is not renamed to runetek5's `EffectAnimType`).
- Real jar packages (`jaclib/`, `jaggl/`, `jagdx/`, `jagtheora/`, `jagex3/jagmisc`,
  `jagex3/graphics2/hw`) keep their names.

**Later revisions:** the same as 647 (runetek5). New classes go where runetek5 keeps the concept
(osclient-nxt, `leaks.py ... --files osrs-paths`). Packaged JVM classes such as BouncyCastle retain
their original paths and member names unless a mapping supplies a name. Unnamed obfuscated
classes in the default package use `class_N`.

**OSRS 235**, root `jagex3/`. Use the names and folders in `osclient-nxt`'s
`libs/game/runetek5/` for shared classes, relative to `jagex3/game/`. For example,
`Component` is in `config/iftype/`, `NPCEntity` is in `scene/entities/`, and
`ServerProt` is in `network/protocol/`. Use those folders for related Java helpers as
well. Keep each helper's name when it represents a separate part of the subsystem.
MIDI2 classes live in `jagex3/midi2/` (and `jagex3/midi2/miditask/`) beside `jagex3/sound/`
and `jagex3/game/audio/`.

**A revision outside these eras:** follow the nearest era's layout, and agree any new layout with
the user before moving classes (`restructure.py` dry-runs first).

## Statics and relocation

From 530 on, the obfuscator scatters statics into unrelated classes. A mapping relocates each one
with `Target/Class.name` (target may be a class that exists only as a relocation target).
Convention: every named static has an explicit target, even its own class. That keeps lazarus's
heuristic unscatter pass from moving anything. A static can never be relocated into an
interface (invalid TypeScript).

### Static initialisation order

Relocation moves a static **and its initialiser**: the assignment the original class's `<clinit>`
made now happens when the target class initialises.

**How the timing works.** Java runs a class's `<clinit>` on first use, statements in order.
lazarus keeps that order within each class:
- it reorders field declarations to follow `<clinit>`;
- it emits module-level initialisers, ordered by the import graph (cyclic groups go through the
  topologically ordered `$internal` barrel);
- for classes in initialisation cycles or with lazy needs, it emits a lazy `$clinit()` with
  `(Owner.$clinit(), Owner.field)` guards at use sites;
- on its own, it moves statics out of cyclic `<clinit>`s on core classes.

So *which* class a static lands in decides *when* its initialiser runs relative to everything else.

**Order does not matter for:** constants, fresh arrays sized by literals, and `new X(...)` whose
constructor touches no statics.

**Order matters when the initialiser:**
- reads another static that now initialises later (it sees 0/null) or earlier (it sees a value
  computed since);
- constructs objects or calls methods that read or write statics. Examples:
  - instances that register themselves in a static list or table, where construction order *is*
    identity (protocol, command or type ids handed out by a counter or list append);
  - shared counters, a shared `Random`, cached lookups.

**Rules:**
- Relocate a static together with the statics its initialiser reads and those whose initialisers
  read it (one target for the group), or leave it in the class the jar has it in. Do not split a
  self-registering family (e.g. all the instances of one protocol class) across targets.
- Prefer a target that initialises no earlier than everything the initialiser reads: the class
  that owns those statics, or a class only they use.
- Run `python clinit_deps.py REV MAPPING` before promoting a mapping. It lists every relocated
  static whose initialiser reads statics initialised elsewhere, or calls code that touches
  statics. Review each item. Registration by explicit id is order-free; registration by counter
  or append is not.
- For anything with side effects, compare against a reference build without relocations
  (`strip_targets.py`, lazarus `--no-unscatter`). Force lazy `$clinit()`s, then compare the
  startup values: the emitted initialisers, and the client's state after boot (e.g. at the login
  screen).

## Applet rows

The decompiler detects `getParameter` names itself. A row adds the value for `dist/jav_config.ws`
and documents it. Take a revision's rows from its own jav_config/skeleton, worded like the
neighbouring hand-made mappings.
