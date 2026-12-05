import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock
import urllib.error

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_model_apps as bma

SPEC = {"version": "1.0.0", "source_date_epoch": 1796256000, "models": [{
    "show_name": "Tiny", "weights_dir": "tiny",
    "model": {"catalog": {"driver": "qwen", "id": "tiny"}, "variant": "q8_0", "files": [{"role": "model", "name": "m.gguf"}],
              "upstream": [{"name": "m.gguf", "url": "https://example.invalid/m.gguf", "sha256": "0" * 64, "size": 4}]},
}]}
# What the download service and `pikg build --content-dir` leave out of a `cydir`.
JUNK = [".DS_Store", "._m.gguf", ".git/HEAD", ".cache/huggingface/x", "m.gguf.cyobj", "dirobj.meta", "object.template",
        "__MACOSX/._m.gguf", "Thumbs.db", "ehthumbs.db", "desktop.ini", "$RECYCLE.BIN/x", "System Volume Information/x"]


class BuildTest(unittest.TestCase):
    def setUp(self):
        self.temp = Path(tempfile.mkdtemp())
        self.addCleanup(lambda: __import__("shutil").rmtree(self.temp))
        (self.temp / "models.json").write_text(json.dumps(SPEC))
        self.weights = self.temp / "weights" / "tiny"
        self.weights.mkdir(parents=True)
        (self.weights / "m.gguf").write_bytes(b"gguf")

    def build(self, *extra):
        argv = ["--prefix", bma.OFFICIAL_PREFIX, "--weights-root", str(self.temp / "weights"), "--out", str(self.temp / "out"),
                "--models", str(self.temp / "models.json"), *extra]
        with mock.patch.object(bma, "run", side_effect=AssertionError("pikg ran")) as run:
            with self.assertRaises((SystemExit, AssertionError)) as raised:
                bma.main(argv)
        return run, raised.exception

    def make(self, root, paths, data=b"junk"):
        for rel in paths:
            (root / rel).parent.mkdir(parents=True, exist_ok=True)
            (root / rel).write_bytes(data)

    def test_junk_is_not_content_and_does_not_stop_a_build(self):
        self.make(self.weights, JUNK)
        os.symlink(self.temp / "nowhere", self.weights / ".dangling")
        os.symlink(self.temp, self.weights / ".outside")
        os.mkfifo(self.weights / ".fifo")
        (self.weights / "sub").mkdir()
        (self.weights / "sub" / "Thumbs.db").write_bytes(b"junk")
        self.assertEqual(bma.served_entries(self.weights), ([Path("sub")], [Path("m.gguf")], []))
        run, error = self.build()
        self.assertIsInstance(error, AssertionError, "a folder with junk goes on to pikg")
        run.assert_called_once()

    def test_what_pikg_refuses_is_refused_before_it_runs(self):
        (self.temp / "elsewhere").mkdir()
        (self.temp / "elsewhere" / "x").write_bytes(b"x")
        (self.weights / "sub").mkdir()
        cases = {
            "dir (symlink to a folder)": lambda: os.symlink(self.weights / "sub", self.weights / "dir"),
            "out (symlink that does not reach a file inside the folder)": lambda: os.symlink(self.temp / "elsewhere" / "x", self.weights / "out"),
            "gone (symlink that does not reach a file inside the folder)": lambda: os.symlink(self.weights / "nowhere", self.weights / "gone"),
            "sub/fifo (special file)": lambda: os.mkfifo(self.weights / "sub" / "fifo"),
        }
        for name, make in cases.items():
            with self.subTest(entry=name):
                make()
                run, error = self.build()
                self.assertIsInstance(error, SystemExit)
                self.assertIn(name, str(error))
                run.assert_not_called()
                (self.weights / name.split(" ")[0]).unlink()
        _, error = self.build()
        self.assertIsInstance(error, AssertionError, "a clean folder goes on to pikg")

    def test_the_serve_root_holds_what_the_cydir_holds(self):
        self.make(self.weights, JUNK + ["sub/b.bin", "empty/.DS_Store"])
        (self.weights / "sub" / "b.bin").write_bytes(b"beta")
        os.symlink(self.weights / "m.gguf", self.weights / "linked.gguf")
        tree = self.temp / "serve" / "tiny-q8-0" / "model"
        bma.lay_out(self.weights, tree, *bma.served_entries(self.weights)[:2])
        laid = sorted(p.relative_to(tree).as_posix() for p in tree.rglob("*"))
        self.assertEqual(laid, ["dirobj.meta", "empty", "linked.gguf", "m.gguf", "sub", "sub/b.bin"])
        self.assertEqual(json.loads((tree / "dirobj.meta").read_text()), {"name": "model"})
        self.assertFalse((tree / "linked.gguf").is_symlink())
        self.assertEqual((tree / "linked.gguf").stat().st_ino, (self.weights / "m.gguf").stat().st_ino)

    def test_only_names_a_model(self):
        _, error = self.build("--only", "tiny-q8-0", "--only", "qwen3.5-27b")
        self.assertIsInstance(error, SystemExit)
        self.assertIn("--only: no model qwen3.5-27b", str(error))
        _, error = self.build("--only", "tiny-q8-0")
        self.assertIsInstance(error, AssertionError)
        with self.assertRaisesRegex(SystemExit, "--only: no model nope"):
            bma.main(["verify", "--prefix", bma.OFFICIAL_PREFIX, "--only", "nope"])

    def test_install_needs_the_official_prefix(self):
        for prefix in ("http://127.0.0.1:18990/ndn", "https://aimeta.buckyos.org/ndn2", "https://mirror.example/ndn"):
            argv = ["--prefix", prefix, "--weights-root", str(self.temp / "weights"), "--out", str(self.temp / "out"),
                    "--models", str(self.temp / "models.json"), "--install"]
            with self.subTest(prefix=prefix), mock.patch.object(bma, "run") as run:
                with self.assertRaisesRegex(SystemExit, "--prefix must be https://aimeta.buckyos.org/ndn"):
                    bma.main(argv)
                run.assert_not_called()
        _, error = self.build("--install")
        self.assertIsInstance(error, AssertionError, "the official prefix goes on")


def file_object(name, data, chunk_size):
    chunks = [data[i:i + chunk_size] for i in range(0, len(data), chunk_size)]
    ids = [bma.sized_id("mix256", len(c), c) for c in chunks]
    objects = {}
    if len(ids) == 1:
        content = ids[0]
    else:
        content = bma.sized_id("clist", len(data), json.dumps(ids, separators=(",", ":")).encode())
        objects[content] = ids
    obj = {"content": content, "create_time": 0, "last_update_time": 0, "name": name, "size": len(data)}
    file_id = bma.object_id("cyfile", obj)
    objects[file_id] = obj
    return file_id, objects, {i: len(c) for i, c in zip(ids, chunks)}


class Service:
    """A download service: objects by id, chunks by id with their sizes."""

    def __init__(self):
        a_id, a_objects, a_chunks = file_object("m.gguf", b"gguf", 32)
        b_id, b_objects, b_chunks = file_object("b.bin", b"0123456", 3)
        sub = {"body": {"b.bin": b_id}, "create_time": 0, "file_count": 1, "file_size": 7, "last_update_time": 0, "name": "sub", "total_size": 7}
        sub_id = bma.object_id("cydir", sub)
        root = {"body": {"m.gguf": a_id, "sub": sub_id}, "create_time": 0, "file_count": 2, "file_size": 11, "last_update_time": 0, "name": "model", "total_size": 11}
        root_id = bma.object_id("cydir", root)
        meta = {"content": root_id, "size": 11, "model": {"files": [{"role": "model", "name": "m.gguf"}], "upstream": [{"name": "m.gguf", "size": 4}]}}
        self.pkg_id = bma.object_id("pkg", meta)
        self.item = {"app_doc": {"pkg_list": {"model": {"pkg_objid": self.pkg_id}}}, "package_meta": meta}
        self.objects = {**a_objects, **b_objects, sub_id: sub, root_id: root, self.pkg_id: meta}
        self.chunks = {**a_chunks, **b_chunks}
        self.ids = {"root": root_id, "sub": sub_id, "a": a_id, "b": b_id}

    def get(self, url):
        obj_id = url.rsplit("/", 1)[1].removesuffix("?resp=raw")
        if obj_id not in self.objects:
            raise urllib.error.HTTPError(url, 404, "Not Found", None, None)
        return json.dumps(self.objects[obj_id], separators=(",", ":")).encode()

    def head(self, url):
        chunk = url.rsplit("/", 1)[1]
        if chunk not in self.chunks:
            raise urllib.error.HTTPError(url, 404, "Not Found", None, None)
        return self.chunks[chunk]

    def verify(self, item=None):
        return bma.verify_item("https://ndn.test/ndn/", item or self.item, get=self.get, head=self.head)


class VerifyTest(unittest.TestCase):
    def test_ids_are_the_services(self):
        # A DirObject and a chunk list as aimeta serves them (qwen3-reranker-0.6b-q8_0).
        root = {"body": {"qwen3-reranker-0.6b-q8_0.gguf": "cyfile:90079dbc6ef281ef8f536f61566e7e2776fde1d5e738d7aa2fb325ff5c9f1f9c"},
                "create_time": 0, "file_count": 1, "file_size": 639153184, "last_update_time": 0, "name": "model", "total_size": 639153184}
        self.assertEqual(bma.object_id("cydir", root), "cydir:ab049eb400a309b79ea17211787ee58ab66b6985ce746e4bc76dc6bd2c14f0ed")
        self.assertEqual(bma.sized_id_size("mix256:808080103c850220c1dbe3c6591ef7782ead1933a7ff2dcb6e799edcd35829c45c0f69e1"), 32 << 20)
        self.assertEqual(bma.sized_id_size("clist:a0e8e2b00211c61309056ef1737597f574e6e9c0173d0044f51894d8d0f0e1e3add7cdb624"), 639153184)
        self.assertTrue(bma.sized_id("mix256", 32 << 20, b"").startswith("mix256:80808010"))

    def test_a_service_that_serves_the_whole_closure_passes(self):
        self.assertEqual(Service().verify(), [])

    def test_what_the_service_lacks_or_changes_is_reported(self):
        service = Service()
        del service.objects[service.ids["root"]]
        errors = service.verify()
        self.assertTrue(any("not served" in e and "the upload is incomplete" in e for e in errors), errors)

        service = Service()
        service.objects[service.pkg_id] = {**service.objects[service.pkg_id], "size": 12}
        self.assertTrue(any("the service answers pkg:" in e for e in service.verify()))

        service = Service()
        item = json.loads(json.dumps(service.item))
        item["package_meta"]["size"] = 12
        self.assertEqual(service.verify(item), [f"PackageMeta {service.pkg_id}: the service has another one"])

        service = Service()
        chunk = next(c for c, size in service.chunks.items() if size == 3)
        del service.chunks[chunk]
        self.assertTrue(any(e.startswith(f"chunk {chunk} of sub/b.bin") for e in service.verify()))

        service = Service()
        service.chunks[chunk] = 2
        self.assertIn(f"chunk {chunk} of sub/b.bin: 2 bytes served", service.verify())

        service = Service()
        service.objects[service.ids["a"]] = {**service.objects[service.ids["a"]], "name": "x.gguf"}
        errors = service.verify()
        self.assertTrue(any(e.startswith(f"file m.gguf {service.ids['a']}: the service answers") for e in errors), errors)
        self.assertIn(f"cydir {service.ids['root']}: no m.gguf, a file the model names", errors)

    def test_the_command_checks_every_item_and_fails_if_one_fails(self):
        service = Service()
        with tempfile.TemporaryDirectory() as items:
            for name in ("a", "b"):
                (Path(items) / f"{name}.model_app.json").write_text(json.dumps(service.item))
            command = ["verify", "--prefix", "https://ndn.test/ndn", "--items", items]
            with mock.patch.object(bma, "http_get", service.get), mock.patch.object(bma, "http_head", service.head), \
                    mock.patch("sys.stdout") as out, mock.patch("sys.stderr"):
                self.assertEqual(bma.main(command), 0)
                printed = "".join(call.args[0] for call in out.write.call_args_list)
                self.assertIn("a\tok", printed)
                self.assertIn("b\tok", printed)
                del service.objects[service.ids["sub"]]
                self.assertEqual(bma.main(command), 1)
                self.assertEqual(bma.main(command + ["--only", "b"]), 1)


if __name__ == "__main__":
    unittest.main()
