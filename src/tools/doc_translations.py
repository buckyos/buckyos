#!/usr/bin/env python3
"""Check the translations of doc/ and sdk/ against their Chinese originals.

The Chinese original of an article is <root>/zh_CN/<path>; its English
translation is <root>/<path> and its translation into another language is
<root>/<lang>/<path> (<root> is doc or sdk). The first line of a translation
names its source and the git blob hash of the source it was made from:

    <!-- source: doc/zh_CN/overview.md blob: <sha1> -->

    python3 src/tools/doc_translations.py check [--strict]
        Lists translations that are missing, stale (the source changed since),
        orphaned (no source any more) or without a source line, and directory
        pages whose "Chinese only" links no longer match what is translated.
        --strict exits 1 when anything is listed.

    python3 src/tools/doc_translations.py header <source.md>
        Prints the first line a translation of <source.md> must carry.

The translation task itself is harness/SKILLS/doc-translate/SKILL.md.
"""

from __future__ import annotations

import argparse
import posixpath
import re
import subprocess
import sys
from pathlib import Path

REPOSITORY = Path(__file__).resolve().parents[2]
ROOTS = ("doc", "sdk")
SOURCE_LANG = "zh_CN"
LANG_DIR = re.compile(r"^[a-z]{2}(_[A-Z]{2})?$")
HEADER = re.compile(r"^<!-- source: (?P<source>\S+) blob: (?P<blob>[0-9a-f]{40}) -->$")
LINK = re.compile(r"\]\(\s*(<[^>\n]+>|[^)\s]+)")


def blob_of(path: Path) -> str:
    return subprocess.run(
        ["git", "hash-object", str(path)], cwd=REPOSITORY, capture_output=True, text=True, check=True
    ).stdout.strip()


def header_for(source: Path) -> str:
    relative = source.resolve().relative_to(REPOSITORY).as_posix()
    return f"<!-- source: {relative} blob: {blob_of(source)} -->"


def languages(root: Path) -> list[str]:
    found = {p.name for p in root.iterdir() if p.is_dir() and LANG_DIR.match(p.name)} if root.is_dir() else set()
    found.discard(SOURCE_LANG)
    return ["en", *sorted(found)]


def translation_dir(root: Path, lang: str) -> Path:
    return root if lang == "en" else root / lang


def originals(root: Path) -> list[str]:
    base = root / SOURCE_LANG
    if not base.is_dir():
        return []
    return sorted(p.relative_to(base).as_posix() for p in base.rglob("*.md"))


def translations(root: Path, lang: str) -> list[str]:
    base = translation_dir(root, lang)
    if not base.is_dir():
        return []
    skip = {SOURCE_LANG, *(l for l in languages(root) if l != "en")} if lang == "en" else set()
    found = []
    for p in base.rglob("*.md"):
        relative = p.relative_to(base)
        if relative.parts[0] in skip:
            continue
        found.append(relative.as_posix())
    return sorted(found)


def directory_page_problems(root: Path, lang: str, translated: set[str]) -> list[str]:
    """A directory page links an article to its translation when there is one, else to the Chinese original."""
    problems = []
    base = translation_dir(root, lang)
    for page in sorted(base.rglob("README.md")):
        relative_page = page.relative_to(base)
        if lang == "en" and relative_page.parts[0] in {SOURCE_LANG, *languages(root)}:
            continue
        page_dir = posixpath.dirname(page.relative_to(REPOSITORY).as_posix())
        for match in LINK.finditer(page.read_text(encoding="utf-8")):
            target = match.group(1).strip("<>").partition("#")[0]
            if not target.endswith(".md") or re.match(r"^[a-zA-Z][\w+.-]*:", target):
                continue
            resolved = posixpath.normpath(posixpath.join(page_dir, target))
            source_prefix = f"{root.name}/{SOURCE_LANG}/"
            own_prefix = f"{translation_dir(root, lang).relative_to(REPOSITORY).as_posix()}/"
            if resolved.startswith(source_prefix):
                article = resolved[len(source_prefix):]
                if article == relative_page.as_posix():
                    continue  # the language switch to this page's own Chinese original
                if article in translated:
                    problems.append(f"{page.relative_to(REPOSITORY)}: links {article} to the Chinese original, but a translation exists")
            elif resolved.startswith(own_prefix) and not (REPOSITORY / resolved).exists():
                problems.append(f"{page.relative_to(REPOSITORY)}: links {resolved}, which does not exist")
    return problems


def check(strict: bool) -> int:
    listed = 0
    for name in ROOTS:
        root = REPOSITORY / name
        sources = originals(root)
        source_set = set(sources)
        for lang in languages(root):
            present = translations(root, lang)
            present_set = set(present)
            missing, stale, orphan, unmarked, current = [], [], [], [], 0
            for article in sources:
                if article not in present_set:
                    missing.append(article)
            for article in present:
                path = translation_dir(root, lang) / article
                first = path.read_text(encoding="utf-8").split("\n", 1)[0].strip()
                match = HEADER.match(first)
                expected_source = f"{name}/{SOURCE_LANG}/{article}"
                if not match:
                    (orphan if article not in source_set else unmarked).append(article)
                    continue
                if article not in source_set or match["source"] != expected_source:
                    orphan.append(article)
                    continue
                if match["blob"] != blob_of(REPOSITORY / expected_source):
                    stale.append(article)
                else:
                    current += 1
            label = f"{name}/ {lang}"
            print(f"{label}: {current} current, {len(stale)} stale, {len(missing)} missing, {len(unmarked)} without source line, {len(orphan)} orphaned")
            for title, items in (("stale", stale), ("missing", missing), ("without source line", unmarked), ("orphaned", orphan)):
                for article in items:
                    print(f"  {title}: {article}")
            listed += len(stale) + len(missing) + len(unmarked) + len(orphan)
            problems = directory_page_problems(root, lang, present_set & source_set)
            for problem in problems:
                print(f"  directory page: {problem}")
            listed += len(problems)
    return 1 if strict and listed else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="command")
    check_parser = sub.add_parser("check", help="list missing, stale and orphaned translations")
    check_parser.add_argument("--strict", action="store_true", help="exit 1 when anything is listed")
    header_parser = sub.add_parser("header", help="print the source line for a translation of SOURCE")
    header_parser.add_argument("source", type=Path)
    args = parser.parse_args()
    if args.command == "header":
        print(header_for(args.source))
        return 0
    return check(getattr(args, "strict", False))


if __name__ == "__main__":
    sys.exit(main())
