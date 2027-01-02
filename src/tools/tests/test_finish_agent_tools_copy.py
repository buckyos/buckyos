import gzip
import hashlib
import importlib.util
import io
import json
import os
import re
import shutil
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "finish_agent_tools_copy.py"
PAPER = Path(__file__).resolve().parents[1] / "buckyos-agent" / "aiws-packages" / "paper"
TEAM_TRIP = Path(__file__).resolve().parents[1] / "buckyos-agent" / "aiws-packages" / "team-trip"
VIBE_CODING = Path(__file__).resolve().parents[1] / "buckyos-agent" / "aiws-packages" / "vibe-coding"


def _load():
    spec = importlib.util.spec_from_file_location("finish_agent_tools_copy", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class FinishAgentToolsCopyTest(unittest.TestCase):
    def _copy(self, temporary: str, imports: dict[str, str]) -> Path:
        directory = Path(temporary) / "buckyos-agent"
        template = directory / "garden-template"
        (template / "test" / "test-results").mkdir(parents=True)
        (template / "test" / "test-results" / "trace.zip").write_bytes(b"trace")
        (template / "test" / "screenshots").mkdir()
        (template / "test" / "screenshots" / "home-light.png").write_bytes(b"png")
        (template / "test" / "garden.spec.ts").write_text("// test\n", encoding="utf-8")
        (template / "dapp_dist").mkdir()
        (template / "dapp_dist" / "garden-news-0.1.0.pikg").write_bytes(b"pikg")
        (template / "web").mkdir()
        (template / "web" / "app.js").write_text("// page\n", encoding="utf-8")
        (directory / "deno.lock").write_text("{}", encoding="utf-8")
        (directory / "deno.json").write_text(json.dumps({"imports": imports}), encoding="utf-8")
        return directory

    def test_development_files_are_left_out_and_no_deno_is_needed_without_npm_imports(self) -> None:
        module = _load()
        with tempfile.TemporaryDirectory() as temporary:
            directory = self._copy(temporary, {"buckyos": "../buckyos-tool/dist/node.mjs"})
            self.assertEqual(module.finish(directory, "/nonexistent/deno"), 0)
            self.assertFalse((directory / "deno.lock").exists())
            template = directory / "garden-template"
            for left_out in ("test/test-results", "test/screenshots", "dapp_dist"):
                self.assertFalse((template / left_out).exists(), left_out)
            # the tests ship with the template: a Work runs them in its copy
            self.assertTrue((template / "test" / "garden.spec.ts").is_file())
            self.assertTrue((template / "web" / "app.js").is_file())
            self.assertFalse((directory / "vendor").exists())

    def test_an_npm_specifier_in_the_source_is_refused(self) -> None:
        module = _load()
        with tempfile.TemporaryDirectory() as temporary:
            directory = self._copy(temporary, {})
            (directory / "lib.ts").write_text('const dom = await import("npm:linkedom@0.18.12");\n', encoding="utf-8")
            self.assertEqual(module.finish(directory, None), 2)

    def test_a_failed_bundle_fails_the_copy(self) -> None:
        module = _load()
        with tempfile.TemporaryDirectory() as temporary:
            directory = self._copy(temporary, {"linkedom": "npm:linkedom@0.18.12"})
            self.assertNotEqual(module.finish(directory, "/bin/false"), 0)
            self.assertEqual(json.loads((directory / "deno.json").read_text(encoding="utf-8"))["imports"]["linkedom"], "npm:linkedom@0.18.12")

    @staticmethod
    def _fake_deno(directory: Path, refuses_default: bool) -> str:
        """A Deno whose `bundle` writes the entry it was given as the bundle (refusing `export { default }` when asked)."""
        path = directory / "fake-deno"
        path.write_text(
            "#!/usr/bin/env python3\n"
            "import sys\n"
            "args = sys.argv[1:]\n"
            "if args[:1] == ['info']:\n"
            "    print('{\"npmPackages\": {}}' if len(args) > 2 else '{\"npmCache\": \"/nonexistent\"}')\n"
            "    sys.exit(0)\n"
            "text = open(args[-1], encoding='utf-8').read()\n"
            f"if {refuses_default!r} and 'default' in text:\n"
            "    sys.exit('No matching export for import \"default\"')\n"
            "open(args[args.index('--output') + 1], 'w', encoding='utf-8').write(text)\n",
            encoding="utf-8",
        )
        path.chmod(0o755)
        return str(path)

    def test_the_bundle_keeps_the_default_export(self) -> None:
        # `export *` alone left postal-mime's only export out, and `import PostalMime from "postal-mime"` failed to load.
        module = _load()
        for refuses_default in (False, True):
            with self.subTest(refuses_default=refuses_default), tempfile.TemporaryDirectory() as temporary:
                directory = self._copy(temporary, {"postal-mime": "npm:postal-mime@4.2.1"})
                self.assertEqual(module.finish(directory, self._fake_deno(Path(temporary), refuses_default)), 0)
                bundle = (directory / "vendor" / "postal-mime.mjs").read_text(encoding="utf-8")
                self.assertIn('export * from "npm:postal-mime@4.2.1";', bundle)
                self.assertEqual('export { default } from "npm:postal-mime@4.2.1";' in bundle, not refuses_default)
                self.assertEqual(json.loads((directory / "deno.json").read_text(encoding="utf-8"))["imports"]["postal-mime"], "./vendor/postal-mime.mjs")


    def _package(self, directory: Path, snapshot: bytes = b'{"format":"aiws-template/1"}\n') -> Path:
        source = directory / "aiws-packages" / "demo"
        (source / "templates" / "board" / "objects").mkdir(parents=True)
        files = {"snapshot.json": snapshot, "objects/abc.jobj": b'{"x":1}'}
        for name, data in files.items():
            (source / "templates" / "board" / name).write_bytes(data)
        listed = sorted([name, hashlib.sha256(data).hexdigest()] for name, data in files.items())
        digest = "sha256:" + hashlib.sha256(json.dumps(listed, separators=(",", ":")).encode()).hexdigest()
        manifest = {"manifest_version": 5, "purpose": "aiws", "host_api": {}, "controls": [],
                    "workspace_templates": [{"id": "board", "title": "Board", "snapshot": "templates/board/snapshot.json", "digest": digest}]}
        (source / "aiws-manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
        (source / "app.json").write_text(json.dumps({"name": "demo", "version": "1.2.3", "owner": "did:bns:buckyos"}), encoding="utf-8")
        (source / "make.ts").write_text("// the generator stays out\n", encoding="utf-8")
        return source

    @staticmethod
    def _read_pikg(path: Path) -> tuple[dict, dict, dict[str, bytes]]:
        with zipfile.ZipFile(path) as archive:
            app_doc = json.loads(archive.read("APPDOC.json"))
            meta = json.loads(archive.read("PACKAGE_META.json"))
            payload = archive.read("aiws.tar.gz")
        (digest, entry), = meta["content_index"].items()
        assert digest == entry["digest"] == "sha256:" + hashlib.sha256(payload).hexdigest() and entry["size"] == len(payload), meta
        with tarfile.open(fileobj=io.BytesIO(gzip.decompress(payload))) as tar:
            files = {m.name: tar.extractfile(m).read() for m in tar.getmembers() if m.isfile()}
        return app_doc, meta, files

    def test_aiws_package_sources_become_pikg_files(self) -> None:
        module = _load()
        with tempfile.TemporaryDirectory() as temporary:
            directory = self._copy(temporary, {})
            source = self._package(directory)
            self.assertEqual(module.finish(directory, "/nonexistent/deno"), 0)
            self.assertFalse(source.exists())
            pikg = directory / "aiws-packages" / "demo-1.2.3.pikg"
            app_doc, meta, files = self._read_pikg(pikg)
            self.assertEqual((app_doc["app_type"], app_doc["did"], app_doc["version"], list(app_doc["pkg_list"])), ("aiws", "did:bns:demo.buckyos", "1.2.3", ["aiws"]))
            canonical = json.dumps(app_doc, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
            self.assertEqual(meta["app_doc_id"], "appdoc:" + hashlib.sha256(canonical).hexdigest())
            self.assertEqual(app_doc["pkg_list"]["aiws"]["pkg_id"], "all.aiws.demo.buckyos.bns.did#1.2.3")
            # the bundle and nothing else of the source
            self.assertEqual(sorted(files), ["aiws-manifest.json", "templates/board/objects/abc.jobj", "templates/board/snapshot.json"])

    def test_a_template_changed_without_its_digest_fails_the_copy(self) -> None:
        module = _load()
        with tempfile.TemporaryDirectory() as temporary:
            directory = self._copy(temporary, {})
            source = self._package(directory)
            (source / "templates" / "board" / "snapshot.json").write_text("{}", encoding="utf-8")
            self.assertEqual(module.finish(directory, "/nonexistent/deno"), 2)
            self.assertFalse((directory / "aiws-packages" / "demo-1.2.3.pikg").exists())

    def test_the_paper_package_packs(self) -> None:
        module = _load()
        app = json.loads((PAPER / "app.json").read_text(encoding="utf-8"))
        pkg_id, pikg = module.pack_aiws(app, module._bundle(PAPER), 1796000000)
        self.assertEqual(pkg_id, "paper.buckyos.bns.did")
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "paper.pikg"
            path.write_bytes(pikg)
            app_doc, _, files = self._read_pikg(path)
        self.assertEqual(app_doc["version"], app["version"])
        manifest = json.loads(files["aiws-manifest.json"])
        self.assertEqual(manifest["manifest_version"], 6)
        templates = {t["id"]: t for t in manifest["workspace_templates"]}
        self.assertEqual(sorted(templates), ["morning", "season"])
        # the paper standard (src/frame/aiworkspace/schemas/paper-template.md): category and the required roles
        self.assertEqual({t["category"] for t in templates.values()}, {"paper"})
        self.assertLessEqual({"hd", "lead", "s1-title", "s1-i1", "analysis"}, set(templates["morning"]["meta"]["roles"]))
        self.assertLessEqual({"hd", "latest", "u1-title", "u1-i1"}, set(templates["season"]["meta"]["roles"]))
        self.assertEqual({t["meta"]["mode"] for t in templates.values()}, {"issue", "living"})
        for t in templates.values():
            self.assertEqual(t["meta"]["kind"], "reading")
            self.assertLessEqual(len(json.dumps(t["meta"], ensure_ascii=False, separators=(",", ":")).encode()), 4096)
            self.assertIn(f"templates/{t['id']}/snapshot.json", files)

    def test_vibe_coding_is_the_console_of_standard_blocks(self) -> None:
        module = _load()
        app = json.loads((VIBE_CODING / "app.json").read_text(encoding="utf-8"))
        # `make.ts --refresh` wrote the package from the sources beside it
        self.assertEqual(app, json.loads((VIBE_CODING / "console" / "app.json").read_text(encoding="utf-8")))
        with tempfile.TemporaryDirectory() as temporary:
            directory = self._copy(temporary, {})
            source = directory / "aiws-packages" / "vibe-coding"
            shutil.copytree(VIBE_CODING, source)
            self.assertEqual(module.finish(directory, "/nonexistent/deno"), 0)
            self.assertFalse(source.exists())
            # what it is made from in console/ is not a second package
            self.assertEqual([path.name for path in source.parent.iterdir()], [f"vibe-coding-{app['version']}.pikg"])
            app_doc, _, files = self._read_pikg(source.parent / f"vibe-coding-{app['version']}.pikg")
        self.assertEqual((app_doc["did"], app_doc["show_name"]), ("did:bns:vibe-coding.buckyos", "VibeCoding 控制台"))
        self.assertEqual(app_doc["pkg_list"]["aiws"]["pkg_id"], f"all.aiws.vibe-coding.buckyos.bns.did#{app['version']}")
        manifest = json.loads(files["aiws-manifest.json"])
        (template,) = manifest["workspace_templates"]
        self.assertEqual((template["id"], template["title"], template["category"], template["meta"]["topic"]),
                         ("vibe-coding", "VibeCoding 控制台", "workspace", "development"))
        self.assertEqual((manifest["controls"], template["requires"].get("controls", [])), ([], []))
        self.assertFalse(any(name.startswith("controls/") for name in files))
        snapshot = json.loads(files[template["snapshot"]])
        self.assertEqual(snapshot["format"], "aiws-template/1")
        root = "templates/vibe-coding/"
        held = {f"{kind}:{digest}": data for name, data in files.items() if name.startswith(root + "objects/")
                for digest, _, kind in [name.rpartition("/")[2].partition(".")]}
        chunks = {f"mix256:{name.rpartition('/')[2].removesuffix('.mix256')}": data for name, data in files.items() if name.startswith(root + "chunks/")}
        # complete: the content, the list of its entities, each entity, each file and its bytes
        index = json.loads(held[json.loads(held[snapshot["content_root"]])["entities"]["file"]])["content"]
        self.assertEqual(len(chunks[index].splitlines()), snapshot["entities"])
        text = b"".join([*held.values(), chunks[index]]).decode("utf-8")
        self.assertLessEqual(set(re.findall(r"\b(?:jobj|cyfile):[0-9a-f]{64}\b", text)), set(held))
        self.assertLessEqual(set(re.findall(r"\bmix256:[0-9a-f]+\b", text)), set(chunks))
        objects = [json.loads(data) for name, data in held.items() if name.startswith("jobj:")]
        # every macro of the sources, each with its program, and the request the Agent carries out
        wishes = [o["content"] for o in objects if o.get("ws_type") == "buckyos.wish"]
        programs = [w["program"]["source"] for w in wishes if w.get("program", {}).get("source")]
        written = [p for part in ("front", "back") for p in (VIBE_CODING / "console" / part).glob("*.js") if p.name != "lib.js"]
        self.assertEqual((len(wishes), len(programs)), (len(written) + 1, len(written)))
        self.assertLessEqual(set(programs), set(held))
        # the names the owner is asked to allow
        self.assertEqual(template["meta"]["commands"], [{"name": "gh", "line": "gh"}, {"name": "workspace", "line": "aiws-workspace"}])
        # the project tool is a file of the workspace, for the owner's Agent to install: the one of the sources
        [tool] = [o["content"] for o in objects if o.get("ws_type") == "buckyos.asset-ref"]
        self.assertEqual((tool["file_name"], tool["media_type"]), ("aiws-workspace.py", "text/plain"))
        self.assertIn((VIBE_CODING / "console" / "device" / "workspace.py").read_bytes(), chunks.values())

    def test_controls_with_dependencies_and_a_template_pack_from_a_clean_copy(self) -> None:
        module = _load()
        with tempfile.TemporaryDirectory() as temporary:
            directory = self._copy(temporary, {})
            source = self._package(directory)
            manifest_path = source / "aiws-manifest.json"
            manifest = json.loads(manifest_path.read_text())
            for name, deps in [("base", []), ("view", ["base"])]:
                folder = source / "controls" / name
                folder.mkdir(parents=True)
                files = {"component.json": json.dumps({"name": name, "deps": deps}).encode(), "view.html": b"<p>demo</p>"}
                for file, data in files.items():
                    (folder / file).write_bytes(data)
                manifest["controls"].append({"ident": name, "dir": f"controls/{name}/", "deps": deps, "digest": module._content_digest(files)})
            manifest["workspace_templates"][0]["requires"] = {"controls": ["view"]}
            manifest_path.write_text(json.dumps(manifest))
            stale = source.parent / "old-1.pikg"
            stale.write_bytes(b"old")
            self.assertEqual(module.pack_aiws_packages(directory), 0)
            self.assertFalse(stale.exists())
            self.assertFalse(source.exists())
            _, _, files = self._read_pikg(source.parent / "demo-1.2.3.pikg")
            self.assertEqual(len([f for f in files if f.startswith("controls/")]), 4)
            self.assertEqual(module.pack_aiws_packages(directory), 0)
            self.assertEqual(list(source.parent.iterdir()), [])

    def test_missing_control_fails_without_removing_source(self) -> None:
        module = _load()
        with tempfile.TemporaryDirectory() as temporary:
            directory = self._copy(temporary, {})
            source = self._package(directory)
            path = source / "aiws-manifest.json"
            manifest = json.loads(path.read_text())
            manifest["workspace_templates"][0]["requires"] = {"controls": ["missing"]}
            path.write_text(json.dumps(manifest))
            self.assertEqual(module.pack_aiws_packages(directory), 2)
            self.assertTrue(path.exists())

    @unittest.skipUnless(os.getenv("AIWS_PACKAGE_TEST") == "1", "set AIWS_PACKAGE_TEST=1 for the generated Team Trip package")
    def test_the_team_trip_package_packs(self) -> None:
        # the scene template of notepads/aiws-scene-template-schema-todo.md §3.10 (S15): manifest 7, its data declared
        module = _load()
        app = json.loads((TEAM_TRIP / "app.json").read_text(encoding="utf-8"))
        pkg_id, pikg = module.pack_aiws(app, module._bundle(TEAM_TRIP), 1796000000)
        self.assertEqual(pkg_id, "team-trip.buckyos.bns.did")
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "team-trip.pikg"
            path.write_bytes(pikg)
            _, _, files = self._read_pikg(path)
        manifest = json.loads(files["aiws-manifest.json"])
        self.assertEqual(manifest["manifest_version"], 7)
        template = next(t for t in manifest["workspace_templates"] if t["id"] == "team-trip")
        self.assertTrue(manifest["controls"])
        self.assertEqual(set(template["requires"]["controls"]), {c["ident"] for c in manifest["controls"]})
        self.assertEqual(template["requires"]["host_api"], manifest["host_api"])
        self.assertEqual(len([name for name in files if name.startswith("templates/team-trip/schemas/")]), 4)
        for c in manifest["controls"]:
            component = json.loads(files[c["dir"] + "component.json"])
            self.assertEqual(c["ident"], component["ident"]["author_did"] + "#" + component["ident"]["name"])
            self.assertEqual(component["host_api"], manifest["host_api"][c["kind"]])
        prefix = "templates/team-trip/objects/"
        directories = [json.loads(data) for name, data in files.items() if name.startswith(prefix) and name.endswith(".jobj")]
        sources = [d["content"]["members"] for d in directories if d.get("ws_type") == "buckyos.dir" and "component.json" in d["content"]["members"]]
        self.assertEqual(len(sources), len(manifest["controls"]))
        for members in sources:
            for member in members.values():
                kind, digest = member["object_id"].split(":")
                self.assertIn(f"{prefix}{digest}.{kind}", files)
        self.assertEqual((template["id"], template["category"]), ("team-trip", "workspace"))
        self.assertEqual(template["data"]["schema"], "https://ndn.buckyos.org/schemas/team-trip/v0.json")
        self.assertEqual({b["to"] for b in template["data"]["bindings"]}, {"group", "table"})
        permissions = json.loads(files["templates/team-trip/permissions.json"])
        self.assertIn("companions", json.dumps(permissions))
        self.assertIn("templates/team-trip/snapshot.json", files)
        self.assertFalse(any(name.startswith("art/") or name.endswith((".woff", ".woff2", ".otf", ".ttf", ".ts")) for name in files))
        images = [data for data in files.values() if data.startswith(b"RIFF")]
        self.assertEqual(len(images), 31)
        postcards = {d["content"]["file_name"] for d in directories if d.get("ws_type") == "buckyos.asset-ref"
                     and d["content"]["file_name"].endswith(("-cover.webp", "-motif.webp"))}
        self.assertEqual(postcards, {f"art-{place}-{role}.webp" for place in ("kiyomizu", "inari", "arashiyama", "nara")
                                     for role in ("cover", "motif")})
        self.assertTrue(all(data[8:12] == b"WEBP" and len(data) <= 512 * 1024 for data in images))
        # a template carries no uploader and no mount (directory control TODO §3.1, §3.5)
        text = "".join(data.decode("utf-8", "replace") for name, data in files.items() if name.startswith("templates/team-trip/"))
        for key in ('"added_by":', '"added_at":', '"links":', '"mount_uploads":', '"mount":'):
            self.assertNotIn(key, text)


if __name__ == "__main__":
    unittest.main()
