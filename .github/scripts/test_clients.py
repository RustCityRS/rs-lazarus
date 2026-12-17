import json
import tarfile
import unittest
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import clients


class ClientWorkflowTests(unittest.TestCase):
    def test_shards_cover_more_than_256_clients_exactly_once(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            for index in range(270):
                family = ("rs2/beta", "rs2", "osrs")[index % 3]
                folder = root / family / str(index // 3)
                folder.mkdir(parents=True)
                (folder / "client.jar").write_bytes(bytes(index % 17 + 1))

            with patch.object(clients, "CLIENTS", root):
                paths = clients.find_clients()
                shards = clients.shard_clients(paths)
                self.assertEqual(shards, clients.shard_clients(list(reversed(paths))))
                output = StringIO()
                with redirect_stdout(output):
                    clients.main(["matrix"])

            self.assertEqual(len(shards), clients.MAX_SHARDS)
            self.assertTrue(all(shards))
            self.assertEqual(json.loads(output.getvalue()), {"shard": list(range(len(shards)))})
            self.assertEqual(len(paths), 270)
            self.assertCountEqual([client for shard in shards for client in shard], paths)

    def test_archive_preserves_project_paths_and_only_packs_publishable_files(self):
        with TemporaryDirectory() as temp:
            root = Path(temp) / "clients"
            paths = [root / "rs2/beta/186", root / "186"]
            archive = Path(temp) / "clients.tar.gz"
            expected = {}

            def decompile(client, output_root):
                project = output_root / client.relative_to(root)
                files = [
                    "README.md", "LICENSE.md", "src/main.ts", "dist/client.js", "tools/bundle.ts", "client.html",
                    "jav_config.ws", "tsconfig.json", "package.json", "bun.lock",
                ]
                if client == paths[0]:
                    files.append("wasm/test.wasm")
                    files.append("resource/candy_bar_middle.gif")
                    files.append("splash6.gif")
                    files.append("dist/splash6.gif")
                for name in files + ["node_modules/ignore.ts", "scratch.log"]:
                    target = project / name
                    target.parent.mkdir(parents=True, exist_ok=True)
                    key = (client.relative_to(root) / name).as_posix()
                    data = (
                        b"param=image=splash6.gif\n"
                        if client == paths[0] and name == "jav_config.ws"
                        else key.encode() + b"\x00\xff"
                    )
                    target.write_bytes(data)
                    if name in files:
                        expected[key] = data
                return project

            with (
                patch.object(clients, "CLIENTS", root),
                patch.object(clients, "decompile", side_effect=decompile) as build,
            ):
                clients.archive_clients(paths, archive)
            self.assertCountEqual([call.args[0] for call in build.call_args_list], paths)

            with tarfile.open(archive) as packed:
                files = [entry for entry in packed if entry.isfile()]
                self.assertCountEqual([entry.name for entry in files], expected.keys())
                for entry in files:
                    self.assertEqual(packed.extractfile(entry).read(), expected[entry.name])

    def test_publishing_a_shard_sends_one_atomic_push(self):
        other, first, second = map(Path, ["osrs/1", "rs2/beta/186", "rs2/742"])
        refs = ["aaa:refs/heads/rs2/beta/186", "bbb:refs/heads/rs2/742"]
        with (
            patch.object(clients, "find_clients", return_value=[other, first, second]),
            patch.object(clients, "shard_clients", return_value=[[other], [first, second]]),
            patch.object(clients, "prepare_branch", side_effect=refs) as prepare,
            patch.object(clients, "git") as git,
            patch.dict("os.environ", {"REMOTE": "test"}),
        ):
            clients.main(["publish", "--shard", "1"])
        self.assertEqual([call.args[0] for call in prepare.call_args_list], [first, second])
        git.assert_called_once_with("push", "--force", "--atomic", "test", *refs)


if __name__ == "__main__":
    unittest.main()
