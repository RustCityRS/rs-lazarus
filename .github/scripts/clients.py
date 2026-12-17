"""Build the clients under clients/ and publish their generated projects on tags.

A client is any folder below clients/ that holds a client.jar, however deeply it is nested.
clients/rs2/742 is generated into out/rs2/742 and published on the branch rs2/742. A client placed
directly in clients/ (clients/742) is generated into out/742 and published on client/742.
"""

import argparse
import hashlib
import json
import os
import subprocess
import tarfile
from datetime import datetime, timezone
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[2]
CLIENTS = ROOT / "clients"
STD = ROOT / "std"
OUT = ROOT / os.environ.get("OUT", "out")
MAX_SHARDS = 16
PUBLISHED = (
    "README.md", "LICENSE.md", "src", "dist", "tools", "client.html", "jav_config.ws",
    "tsconfig.json", "package.json", "bun.lock",
)


def build_time(jar: Path) -> datetime:
    with ZipFile(jar) as archive:
        class_times = (entry.date_time for entry in archive.infolist() if entry.filename.endswith(".class"))
        first = min(class_times, default=None)
    if first is None:
        raise ValueError(f"{jar} contains no class files")
    return datetime(*first, tzinfo=timezone.utc)


def find_clients() -> list[Path]:
    """Every folder below clients/ that holds a client.jar, in path order."""
    return sorted(jar.parent for jar in CLIENTS.rglob("client.jar"))


def locate(client: Path) -> Path:
    """The client's path below clients/: `rs2/742`, or `742` directly in clients/."""
    return client.relative_to(CLIENTS)


def shard_clients(clients: list[Path]) -> list[list[Path]]:
    """Assign the largest JARs first, using their size to estimate build work."""
    shards = [[] for _ in range(min(len(clients), MAX_SHARDS))]
    weights = [0] * len(shards)
    weighted = [(client, (client / "client.jar").stat().st_size) for client in clients]
    weighted.sort(key=lambda item: (-item[1], locate(item[0]).as_posix()))
    for client, size in weighted:
        index = min(range(len(shards)), key=lambda i: (weights[i], len(shards[i])))
        shards[index].append(client)
        weights[index] += size
    return shards


def branch(client: Path) -> str:
    """The branch a client is published on: its own path, `client/<revision>` when it has no group."""
    path = locate(client)
    return path.as_posix() if len(path.parts) > 1 else f"client/{path.name}"


def decompile(client: Path, output_root: Path = OUT) -> Path:
    exe = "lazarus.exe" if os.name == "nt" else "lazarus"
    lazarus = os.environ.get("LAZARUS", f"target/release/{exe}")
    if os.path.dirname(lazarus):
        lazarus = ROOT / lazarus
    out = output_root / locate(client)
    jar = client / "client.jar"
    args = [
        lazarus, "decompile", "client.jar", "-o", out, "--rev", client.name, "-m", "mapping.tsv",
        "--built", build_time(jar).date().isoformat(), "--std-path", STD,
        "--soundfont", STD / "csrc/tinymidipcm/SCC1_Florestan.sf2",
    ]
    if (client / "loader.jar").is_file():
        args.extend(["--overlay", "loader.jar"])
    print(f"Decompiling {locate(client).as_posix()}", flush=True)
    subprocess.run(args, cwd=client, check=True)
    subprocess.run(["bun", "install"], cwd=out, check=True)
    subprocess.run(["node", STD / "node_modules/typescript/bin/tsc", "--noEmit", "-p", out], check=True)
    return out


def splash_asset(out: Path) -> str | None:
    config = out / "jav_config.ws"
    if not config.is_file():
        return None
    name = None
    for line in config.read_text(encoding="utf-8", errors="replace").splitlines():
        if line.startswith("param=image="):
            candidate = line.removeprefix("param=image=").strip()
            if candidate and candidate not in (".", "..") and not any(ch in candidate for ch in ("/", "\\", ":")):
                name = candidate
    return name if name and (out / name).is_file() else None


def published_files(out: Path) -> tuple[str, ...]:
    files = list(PUBLISHED)
    if (out / "wasm").is_dir():
        files.append("wasm")
    if (out / "resource").is_dir():
        files.append("resource")
    splash = splash_asset(out)
    if splash is not None and splash not in files:
        files.append(splash)
    return tuple(files)


def archive_clients(clients: list[Path], archive_path: Path) -> None:
    """Build and type-check one client at a time, keeping only its publishable files."""
    archive_path = archive_path.resolve()
    archive_path.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=archive_path.parent) as staging:
        tar_path = Path(staging) / "clients.tar.gz"
        with tarfile.open(tar_path, "w:gz", compresslevel=1) as archive:
            for client in clients:
                with TemporaryDirectory(dir=staging) as scratch:
                    out = decompile(client, Path(scratch))
                    for name in published_files(out):
                        archive.add(out / name, arcname=(locate(client) / name).as_posix())
        tar_path.replace(archive_path)


def git(*args, cwd=ROOT, env=None):
    return subprocess.check_output(["git", *args], cwd=cwd, env=env, text=True).strip()


def prepare_branch(client: Path) -> str:
    """Stage the client as a parentless commit and return its push refspec."""
    git_dir = git("rev-parse", "--absolute-git-dir")
    head = git("rev-parse", "HEAD")
    version = os.environ.get("GITHUB_REF_NAME") or git("describe", "--tags", "--always")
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
        git(
            "--git-dir", git_dir, "--work-tree", ".", "add", "--force", "--", *published_files(out),
            cwd=out, env=env,
        )
        tree = git("--git-dir", git_dir, "write-tree", env=env)
        commit = git("--git-dir", git_dir, "commit-tree", tree, "-m", "\n".join(lines), env=env)
    destination = branch(client)
    print(f"Prepared {destination}: {commit}, dated {date}", flush=True)
    return f"{commit}:refs/heads/{destination}"


def publish(clients: list[Path], *, atomic: bool = False) -> None:
    if not clients:
        return
    refspecs = [prepare_branch(client) for client in clients]
    options = ["--force"]
    if atomic:
        options.append("--atomic")
    git("push", *options, os.environ.get("REMOTE", "origin"), *refspecs)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("matrix", help="Print the GitHub Actions shard matrix as JSON.")
    build = commands.add_parser("decompile")
    release = commands.add_parser("publish")
    for command in (build, release):
        command.add_argument("--shard", type=int, help="Process only this zero-based shard.")
    build.add_argument("--archive", type=Path, help="Build in temporary directories and write a .tar.gz for publication.")
    args = parser.parse_args(argv)
    clients = find_clients()
    if args.command == "matrix":
        print(json.dumps({"shard": list(range(len(shard_clients(clients))))}))
        return
    if args.shard is not None:
        shards = shard_clients(clients)
        if not 0 <= args.shard < len(shards):
            parser.error(f"shard {args.shard} does not exist ({len(shards)} available)")
        clients = shards[args.shard]
    if args.command == "publish":
        if args.shard is not None:
            publish(clients, atomic=True)
        else:
            for client in clients:
                publish([client])
    elif args.archive is not None:
        archive_clients(clients, args.archive)
    else:
        for client in clients:
            decompile(client)


if __name__ == "__main__":
    main()
