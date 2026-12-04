"""Dump clients/<rev>/client.jar to WORK/jar-<rev>.json with tools/jardump (built on first use).

usage: python dump.py REV [REV ...]

The JSON has every class, field and method, each method's decoded instructions (offset, length,
opcode, resolved operand) and its local webs exactly as lazarus keys `local` rows (slot, start).
"""
import os
import subprocess
import sys
from pathlib import Path

from common import WORK, client_dir

TOOL = Path(__file__).resolve().parents[1] / "tools" / "jardump"
EXE = TOOL / "target" / "release" / ("jardump.exe" if os.name == "nt" else "jardump")

if len(sys.argv) < 2:
    sys.exit(__doc__)
if not EXE.exists():
    subprocess.run(["cargo", "build", "--release"], cwd=TOOL, check=True)
for rev in sys.argv[1:]:
    jar = client_dir(rev) / "client.jar"
    out = WORK / f"jar-{rev}.json"
    with open(out, "w", encoding="utf8") as fh:
        subprocess.run([str(EXE), str(jar)], stdout=fh, check=True)
    print(f"{rev}: {out} ({out.stat().st_size // 1024} KB)")
