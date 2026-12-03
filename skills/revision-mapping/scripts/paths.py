"""Print where everything is: the repo, the work folder, the clients, the tools this skill needs,
and the optional reference checkouts. Run it first in a new environment.

usage: python paths.py

Set any of these environment variables to override a location: REPO, WORK, ZIG (zig compiler),
FFMPEG, OSCLIENT_NXT, RS_MAJULA, CLIENT_TS.
"""
import os
import shutil
import sys

from common import CLIENTS, REPO, RESOURCES, WORK

print(f"REPO     {REPO}")
print(f"WORK     {WORK}")
revs = sorted(p.name for p in CLIENTS.iterdir() if p.is_dir()) if CLIENTS.exists() else []
print(f"clients  {', '.join(revs) or '(none)'}")
exe = REPO / "target" / "release" / ("lazarus.exe" if os.name == "nt" else "lazarus")
print(f"lazarus  {exe if exe.exists() else 'not built: cargo build --release'}")
for tool in ("cargo", "node", "bun", "git"):
    print(f"{tool:8} {shutil.which(tool) or 'NOT FOUND'}")
print(f"zig      {os.environ.get('ZIG') or shutil.which('zig') or 'NOT FOUND (set ZIG)'}")
print(f"ffmpeg   {os.environ.get('FFMPEG') or shutil.which('ffmpeg') or 'not found (only needed for --soundfont)'}")
for name, path in RESOURCES.items():
    print(f"{name:12} {path} {'' if path.exists() else '(missing: optional, set ' + name + ')'}")
print(f"python   {sys.version.split()[0]}")
