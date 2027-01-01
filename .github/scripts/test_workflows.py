"""Rules every workflow keeps: third-party actions pinned to a commit, a pushed tag released as it is."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github" / "workflows"
# GitHub's own actions. Any other action runs code of its owner's choosing with the job's token and secrets, so it is
# pinned to a commit, with the ref it was taken from as a comment.
FIRST_PARTY = {"actions", "github"}
USES = re.compile(r"""^\s*(?:-\s+)?uses:\s*(['"]?)(?P<ref>[^'"\s]+)\1\s*(?:#\s*(?P<comment>\S.*))?$""")
# A pushed tag already names the commit. Giving its SHA as --target makes GitHub ask GITHUB_TOKEN for the workflows
# permission when the commit changes a workflow and no branch points at it: HTTP 403 (ext-llm v1.1.0, v1.1.1).
TAG_OR_TARGET = 'if [[ "$GITHUB_REF" == refs/tags/* ]]; then where=(--verify-tag); else where=(--target "$GITHUB_SHA"); fi'
TAG_PUSH = re.compile(r"^  push:\n(?:    .*\n)*?    tags:", re.M)
SHA_TARGET = re.compile(r"""--target[ =]['"]?(\$GITHUB_SHA|\$\{GITHUB_SHA\}|\$\{\{ *github\.sha *\}\})""")


def workflows():
    return sorted(path for pattern in ("*.yml", "*.yaml") for path in WORKFLOWS.glob(pattern))


def unpinned(text):
    """The `uses:` of third-party actions that are not a commit with a comment, as "<line>: <action>"."""
    problems = []
    for number, line in enumerate(text.splitlines(), 1):
        match = USES.match(line)
        if not match:
            continue
        ref = match["ref"]
        if ref.startswith("./") or ref.split("/", 1)[0] in FIRST_PARTY:
            continue
        if ref.startswith("docker://"):
            pinned = re.search(r"@sha256:[0-9a-f]{64}$", ref)
        else:
            pinned = re.search(r"@[0-9a-f]{40}$", ref) and match["comment"]
        if not pinned:
            problems.append(f"{number}: {ref}")
    return problems


def release_targets(text):
    """In a workflow a pushed tag runs, the lines that give a release --target other than through TAG_OR_TARGET."""
    if not TAG_PUSH.search(text):
        return []
    problems = []
    lines = text.splitlines()
    for number, line in enumerate(lines, 1):
        command = line
        follow = number
        while command.rstrip().endswith("\\") and follow < len(lines):
            command = command.rstrip()[:-1] + " " + lines[follow].strip()
            follow += 1
        if line.strip() == TAG_OR_TARGET:
            continue
        if ("gh release create" in command and "--target" in command) or SHA_TARGET.search(line):
            problems.append(f"{number}: {line.strip()}")
    return problems


SHA = "8aa5831fb8d48d8f76594c7ddde61ae58019f550"


class ActionPinTest(unittest.TestCase):
    def test_every_third_party_action_is_pinned_to_a_commit(self):
        for path in workflows():
            with self.subTest(workflow=path.name):
                self.assertEqual(unpinned(path.read_text(encoding="utf-8")), [])

    def test_what_counts_as_pinned(self):
        text = "\n".join([
            f"      - uses: docker/login-action@{SHA} # v4",
            "      - uses: docker/login-action@v4",
            f"        uses: ryand56/r2-upload-action@{SHA}",
            "      - uses: actions/checkout@v6",
            "      - uses: github/codeql-action/init@v4",
            "    uses: ./.github/workflows/build-linux.yml",
            "      - uses: dtolnay/rust-toolchain@stable",
            f"      - uses: 'pnpm/action-setup@{SHA[:39]}' # v4",
            f"      - uses: \"denoland/setup-deno@{SHA}\"  # v2",
            "      - uses: docker://alpine:3.20",
            "      - uses: docker://alpine@sha256:" + "a" * 64,
            "        # uses: someone/else@v1",
        ])
        self.assertEqual(unpinned(text), [
            "2: docker/login-action@v4",
            f"3: ryand56/r2-upload-action@{SHA}",
            "7: dtolnay/rust-toolchain@stable",
            f"8: pnpm/action-setup@{SHA[:39]}",
            "10: docker://alpine:3.20",
        ])


class WindowsReleaseTest(unittest.TestCase):
    def test_static_crt_check_covers_the_staged_release(self):
        workflow = (WORKFLOWS / "build-windows.yml").read_text(encoding="utf-8")
        target = "${{ inputs.arch }}-pc-windows-msvc"
        build = workflow.index(f"python buckyos-build.py --app=buckyos --target={target}")
        install = workflow.index("buckyos-install --app=buckyos", build)
        verify = workflow.index("python -m buckyos_devkit.windows_crt", install)
        archive = workflow.index("tar -czf", verify)
        command = workflow[verify:archive].splitlines()[0]
        self.assertIn(f'--app buckyos --target {target} --root "$payloadRoot"', command)
        self.assertIn("--require-static computer_native.lib", command)
        self.assertEqual(re.findall(r"--third-party (\S+)", command), ["libexec/buckyos-tool/runtime/deno.exe"])
        self.assertIn("staged/buckyos/bin/buckyos-agent-daemon/buckyos_agent_daemon.exe", workflow[verify:archive])
        self.assertIn("doctor --json", workflow[verify:archive])


class ReleaseTargetTest(unittest.TestCase):
    def test_a_pushed_tag_is_released_as_it_is(self):
        for path in workflows():
            with self.subTest(workflow=path.name):
                self.assertEqual(release_targets(path.read_text(encoding="utf-8")), [])

    def test_what_counts_as_a_target_on_a_tag(self):
        tag = "on:\n  workflow_dispatch:\n  push:\n    branches: [main]\n    tags:\n      - 'x-v*'\n"
        body = "\n".join([
            "jobs:",
            "  publish:",
            "    steps:",
            "      - run: |",
            '          gh release create "x-v$VERSION" --target "$GITHUB_SHA" --title x a',
            '          gh release create "x-v$VERSION" \\',
            '            --target "$GITHUB_SHA" --title x a',
            "          " + TAG_OR_TARGET,
            '          gh release create "x-v$VERSION" "${where[@]}" --title x a',
            '          where=(--target "${{ github.sha }}")',
            "          python3 verify.py --target '${{ matrix.target }}'",
            "          gh release create x-latest --title x a",
        ])
        self.assertEqual(release_targets(tag + body), [
            '11: gh release create "x-v$VERSION" --target "$GITHUB_SHA" --title x a',
            '12: gh release create "x-v$VERSION" \\',
            '13: --target "$GITHUB_SHA" --title x a',
            '16: where=(--target "${{ github.sha }}")',
        ])
        dispatch = "on:\n  workflow_dispatch:\n  push:\n    branches: [main]\n"
        self.assertEqual(release_targets(dispatch + body), [])


if __name__ == "__main__":
    unittest.main()
