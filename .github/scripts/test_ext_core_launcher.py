import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


BUILD_SCRIPT = Path(__file__).resolve().parents[2] / "publish/exttool/ext-core/build.sh"


# What a fake `buckyos` does with `ext-tools ensure ext-core <item> --root <tools>`: records its arguments, says how
# far it got, and either places the item where --root says (as the node's download does) or fails.
FAKE_BUCKYOS = """#!/bin/sh
PATH="/usr/bin:/bin:$PATH"
printf '%s|' "$@" > "${0%/*}/calls"
if [ -e "${0%/*}/fails" ]; then echo 'ext-tools: downloading browser failed: no network' >&2; exit 1; fi
item="$6/online/browser/rev-7"
mkdir -p "$item"
: > "$item/the browser-bin"
cat > "$item/the browser" <<'EOS'
#!/bin/sh
printf "%s|" started "$@"
EOS
chmod 755 "$item/the browser"
echo 'downloading browser: 100% of 1 MiB'
"""


@unittest.skipIf(os.name == "nt", "a POSIX launcher")
class OnlineLauncherTest(unittest.TestCase):
    """bin/chromium finds <tools>/online/chromium from wherever a node has the package, and has the node download it
    on its first use (`buckyos ext-tools ensure`)."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()
        source = BUILD_SCRIPT.read_text(encoding="utf-8")
        function = source[source.index("unix_online_launcher() {"):source.index("# A prefix's data directories")]
        payload = self.root / "payload"
        (payload / "bin").mkdir(parents=True)
        script = "set -euo pipefail\n" + function + '\nunix_online_launcher "$1" browse browser "rev-7/the browser-bin" "rev-7/the browser" "The Browser"\n'
        subprocess.run([shutil.which("bash"), "--noprofile", "--norc", "-s", "--", str(payload)], input=script, text=True, check=True, timeout=30)
        # What a payload carries of the item: its overlay, without the downloaded file.
        (payload / "online/browser/rev-7").mkdir(parents=True)
        self.payload = payload
        # A PATH with what the launcher runs and no buckyos; another with a fake one first.
        system = self.root / "system-bin"
        system.mkdir()
        (system / "readlink").symlink_to(shutil.which("readlink"))
        self.without_buckyos = str(system)
        self.fake = self.root / "fake-bin"
        self.fake.mkdir()
        (self.fake / "buckyos").write_text(FAKE_BUCKYOS)
        (self.fake / "buckyos").chmod(0o755)
        self.with_buckyos = f"{self.fake}{os.pathsep}{system}"

    def install(self, root, *inside):
        tools = self.root / root
        package = tools.joinpath(*inside)
        package.parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(self.payload, package)
        return tools, package / "bin/browse"

    def download(self, tools):
        item = tools / "online/browser/rev-7"
        item.mkdir(parents=True, exist_ok=True)
        (item / "the browser-bin").write_text("")
        (item / "the browser").write_text('#!/bin/sh\nprintf "%s|" started "$@"\n')
        (item / "the browser").chmod(0o755)

    def run_launcher(self, launcher, *args, path=None):
        env = dict(os.environ, PATH=path or self.without_buckyos)
        return subprocess.run([str(launcher), *args], text=True, capture_output=True, timeout=30, env=env)

    def test_the_item_is_found_from_the_tools_directory_a_version_and_a_staging_directory(self):
        # The last two: a tools directory that is itself in a directory called staging or versions.
        for root, *inside in (("a",), ("b", "versions", "ext-core", "1.0.0-0123456789ab"), ("c", "staging", "ext-core-0123456789ab-1"),
                              ("staging/d",), ("versions/ext-core/e",)):
            with self.subTest(root=root, inside=inside):
                tools, launcher = self.install(root, *inside)
                failed = "browse: The Browser is not on this node: the download on first use failed; try again with: buckyos ext-tools ensure ext-core browser\n"
                missing = self.run_launcher(launcher, "--version")
                self.assertEqual((missing.returncode, missing.stdout), (127, ""))
                self.assertEqual(missing.stderr, "browse: the buckyos command, which downloads The Browser on first use, is not on PATH\n" + failed)
                # The node's download fails: its reason, then the launcher's.
                (self.fake / "fails").write_text("")
                refused = self.run_launcher(launcher, "--version", path=self.with_buckyos)
                self.assertEqual((refused.returncode, refused.stdout), (127, ""))
                self.assertEqual(refused.stderr, "ext-tools: downloading browser failed: no network\n" + failed)
                # It downloads: the launcher goes on with the command, the progress on stderr only. The two last
                # layouts (a tools directory inside staging/ or versions/) are given the directory above as the root:
                # the lookup takes them for a package's staging or version directory.
                (self.fake / "fails").unlink()
                fetched = self.run_launcher(launcher, "--flag", "two words", path=self.with_buckyos)
                self.assertEqual((fetched.returncode, fetched.stdout), (0, "started|--flag|two words|"), fetched.stderr)
                self.assertEqual(fetched.stderr, "downloading browser: 100% of 1 MiB\n")
                root_given = Path((self.fake / "calls").read_text().split("|")[5])
                expected = {"staging/d": self.root, "versions/ext-core/e": self.root}.get(root, tools)
                self.assertEqual((self.fake / "calls").read_text(), f"ext-tools|ensure|ext-core|browser|--root|{expected}|")
                # Downloaded again by hand where the tools directory really is: found from every layout.
                shutil.rmtree(root_given / "online/browser/rev-7")
                (root_given / "online/browser/rev-7").mkdir()
                self.download(tools)
                found = self.run_launcher(launcher, "--flag", "two words")
                self.assertEqual((found.returncode, found.stdout, found.stderr), (0, "started|--flag|two words|", ""))
                if inside:
                    # The launcher a node runs is a copy in <tools>/bin, also reached through a link.
                    (tools / "bin").mkdir()
                    shutil.copy2(launcher, tools / "bin/browse")
                    (tools / "browse-link").symlink_to("bin/browse")
                    for entry in (tools / "bin/browse", tools / "browse-link"):
                        self.assertEqual(self.run_launcher(entry).stdout, "started|")


if __name__ == "__main__":
    unittest.main()
