# Revision 858

The supplied mapping links this client to [OpenRS2 cache #1240](https://archive.openrs2.org/caches/runescape/1240). Run this command from the revision directory after [building Lazarus](../../../README.md#build).

```sh
../../../target/release/lazarus decompile client.jar -o ../../../out/rs3/858 --rev 858 -m mapping.tsv
```

The 1,224 [CS2 rows](../../../README.md#relink-clientscript-opcodes) target the lookup returned by `wc.n(I)[Lrc;`. To use the original JAR's IDs, omit those rows from a copy of the mapping and pass it with `-m`.

For another compatible cache, use its opcode table to replace the `name` column of the CS2 rows. Match commands by mnemonic. Keep `slot` fixed even when switching between two remapped caches. For example, with a two-column `mnemonic,id` file named `opcodes.txt`, run the following Python code here and pass `-m alternate.tsv` to the command above.

```python
from pathlib import Path

ids = {}
for line in Path("opcodes.txt").read_text(encoding="utf-8").splitlines():
    command, opcode = line.split(",")
    if command in ids:
        raise ValueError(f"Duplicate command {command}")
    ids[command] = int(opcode)

rows = Path("mapping.tsv").read_text(encoding="utf-8").splitlines()
for i, line in enumerate(rows):
    cells = line.split("\t")
    if cells[0] == "cs2":
        cells[6] = str(ids.pop(cells[7]))
        rows[i] = "\t".join(cells)
if ids:
    raise ValueError(f"Unmatched commands {list(ids)}")
Path("alternate.tsv").write_text("\n".join(rows) + "\n", encoding="utf-8")
```

The cache IDs and command names come from [zwyz's revision 858 table](https://github.com/zwyz/rs3-cache/blob/1e275eb4c49afbb3782861e416d1244d66b1eba3/data/opcodes-858-1240.txt), used under the [MIT license](LICENSE-rs3-cache.txt).
