from pathlib import Path
import re
import sys

root = Path(__file__).resolve().parents[2] / 'src/frame'
sources = [
    *(root / 'aiworkspace' / area for area in ('controls', 'aiws', 'print', 'core/src', 'store/src', 'server/src', 'wasm/src')),
    root / 'desktop/src/app/aiworkspace',
    root / 'desktop/src/i18n/aiworkspace',
]
forbidden = re.compile(
    r"team-trip|trip_(panel|bar|day)|(?:config|scene)(?:\??\.|\[['\"])trip\b|\bTrip(?:Panel|Quick)\b"
    r"|(?:from\s*|import\s*\(?\s*)['\"][^'\"]*(?:/trip/|/trip['\"])|trip-quick|['\"]trip['\"]\s*=>"
    r"|(?:\.get\(\s*|\[\s*)['\"]trip['\"]|\btrip\s*:",
    re.IGNORECASE,
)
errors = 0
for directory in sources:
    if not directory.is_dir():
        sys.exit(f"AIWS production source missing: {directory}")
    for file in sorted(directory.rglob("*")):
        if file.suffix not in {".rs", ".ts", ".tsx", ".js", ".mjs", ".css", ".json"}:
            continue
        if file.stem.endswith(("_test", ".test", ".spec")) or {"tests", "examples", "fixtures"}.intersection(file.relative_to(directory).parts):
            continue
        for number, line in enumerate(file.read_text(encoding="utf-8").splitlines(), 1):
            if forbidden.search(line):
                print(f"{file.relative_to(root)}:{number}: {line.strip()[:160]}")
                errors += 1
if errors:
    sys.exit(f"Move {errors} Team Trip dependencies out of the AIWS host")
