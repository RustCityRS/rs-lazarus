"""Build the clients under clients/ and publish their generated projects on tags.

A client is any folder below clients/ that holds a client.jar, however deeply it is nested.
clients/rs2/742 is generated into out/rs2/742 and published on the branch rs2/742. A client placed
directly in clients/ (clients/742) is generated into out/742 and published on client/742.
"""

import argparse
import hashlib
import os
import subprocess
from datetime import datetime, timezone
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2]
STD = ROOT / "std"
OUT = ROOT / os.environ.get("OUT", "out")
PUBLISHED = (
    "README.md", "src", "dist", "tools", "client.html", "jav_config.ws",
    "tsconfig.json", "package.json", "bun.lock",
)


def build_time(jar: Path) -> datetime:
    with ZipFile(jar) as archive:
        class_times = (entry.date_time for entry in archive.infolist() if entry.filename.endswith(".class"))
        first = min(class_times, default=None)
    if first is None:
        raise ValueError(f"{jar} contains no class files")
    return datetime(*first, tzinfo=timezone.utc)


CLIENTS = ROOT / "clients"


def find_clients() -> list[Path]:
    """Every folder below clients/ that holds a client.jar, in path order."""
    return sorted(jar.parent for jar in CLIENTS.rglob("client.jar"))


def locate(client: Path) -> Path:
    """The client's path below clients/: `rs2/742`, or `742` directly in clients/."""
    return client.relative_to(CLIENTS)


def branch(client: Path) -> str:
    """The branch a client is published on: its own path, `client/<revision>` when it has no group."""
    path = locate(client)
    return path.as_posix() if len(path.parts) > 1 else f"client/{path.name}"


def decompile(client: Path) -> None:
    exe = "lazarus.exe" if os.name == "nt" else "lazarus"
    lazarus = os.environ.get("LAZARUS", f"target/release/{exe}")
    if os.path.dirname(lazarus):
        lazarus = ROOT / lazarus
    out = OUT / locate(client)
    jar = client / "client.jar"
    args = [
        lazarus, "decompile", "client.jar", "-o", out, "--rev", client.name, "-m", "mapping.tsv",
        "--built", build_time(jar).date().isoformat(),
        "--soundfont", STD / "csrc/tinymidipcm/SCC1_Florestan.sf2",
    ]
    if (client / "loader.jar").is_file():
        args.extend(["--overlay", "loader.jar"])
    subprocess.run(args, cwd=client, check=True)
    subprocess.run(["bun", "install"], cwd=out, check=True)
    subprocess.run(["node", STD / "node_modules/typescript/bin/tsc", "--noEmit", "-p", out], check=True)


def git(*args, cwd=ROOT, env=None):
    return subprocess.check_output(["git", *args], cwd=cwd, env=env, text=True).strip()


def publish(client: Path) -> None:
    git_dir = git("rev-parse", "--absolute-git-dir")
    head = git("rev-parse", "HEAD")
    version = os.environ.get("GITHUB_REF_NAME") or git("describe", "--tags", "--always")
    remote = os.environ.get("REMOTE", "origin")
    out = OUT / locate(client)
    jar = client / "client.jar"
    date = build_time(jar).isoformat()
    source = client.relative_to(ROOT).as_posix()
    lines = [
        f"RuneScape {client.name}", "",
        f"Client built {date}.",
        f"Decompiled by rs-lazarus {version} from {source}/ at {head}.", "",
    ]
    for path in [jar, client / "loader.jar"]:
        if path.is_file():
            lines.append(f"{source}/{path.name}  SHA-256 {hashlib.sha256(path.read_bytes()).hexdigest()}")

    # Stage only the generated project in a separate index for its parentless commit.
    with TemporaryDirectory() as tmp:
        env = {
            **os.environ,
            "GIT_INDEX_FILE": str(Path(tmp) / "index"),
            "GIT_AUTHOR_NAME": "github-actions[bot]",
            "GIT_AUTHOR_EMAIL": "41898282+github-actions[bot]@users.noreply.github.com",
            "GIT_COMMITTER_NAME": "github-actions[bot]",
            "GIT_COMMITTER_EMAIL": "41898282+github-actions[bot]@users.noreply.github.com",
            "GIT_AUTHOR_DATE": date,
            "GIT_COMMITTER_DATE": date,
        }
        files = list(PUBLISHED)
        if (out / "wasm").is_dir():
            files.append("wasm")
        git("--git-dir", git_dir, "--work-tree", ".", "add", "--force", "--", *files, cwd=out, env=env)
        tree = git("--git-dir", git_dir, "write-tree", env=env)
        commit = git("--git-dir", git_dir, "commit-tree", tree, "-m", "\n".join(lines), env=env)
    git("push", "--force", remote, f"{commit}:refs/heads/{branch(client)}")
    print(f"{branch(client)}: {commit}, dated {date}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=("decompile", "publish"))
    run = decompile if parser.parse_args().command == "decompile" else publish
    for folder in find_clients():
        run(folder)
