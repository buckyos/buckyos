#!/usr/bin/env python3
"""发布前测试计划的工具：冻结版本、检查用例覆盖、检查样本、建执行记录、出报告。

    python3 tools/rtp.py items                      列出计划项
    python3 tools/rtp.py check                      每条计划项都有用例，脚本用例都有文档
    python3 tools/rtp.py samples --dir <样本目录>    样本集是否齐全（samples/manifest.json）
    python3 tools/rtp.py freeze --run <run> ...     记录被测版本（计划 §4 步骤 1）
    python3 tools/rtp.py init-run --run <run>       生成 runs/<run>/manual.md
    python3 tools/rtp.py report --run <run>         生成 runs/<run>/report.md（计划 §10）

只用 Python 标准库。路径都相对 test/release_test_plan/。
"""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

PLAN_DIR = Path(__file__).resolve().parent.parent
PLAN = PLAN_DIR / "README.md"
CASES_DIR = PLAN_DIR / "cases"
SPECS_DIR = PLAN_DIR / "e2e" / "specs"
RUNS_DIR = PLAN_DIR / "runs"
MANIFEST = PLAN_DIR / "samples" / "manifest.json"

ITEM_RE = re.compile(r"\b(J|INS|AI|MSG|WS|FILE|SYS|SSO|HS)-\d{2}\b")
CASE_HEAD_RE = re.compile(r"^###\s+((?:SMOKE-\d+)|(?:[A-Z]+-\d+\.\d+[a-z]?))\s+(.*)$")
SPEC_TITLE_RE = re.compile(r"""\btest(?:\.(?:only|fixme|skip))?\(\s*['"`]((?:SMOKE-\d+)|(?:[A-Z]+-\d+\.\d+[a-z]?))\s""")
ZONES = ["Z1", "Z2", "Z3", "Z4", "Z5"]
OTHER_SLOTS = ["被控电脑-Windows", "被控电脑-macOS", "迁移目标机", "干净的 Linux 机器", "手机"]
RESULTS = ["FAIL", "INCONCLUSIVE", "NOT_RUN", "PASS"]  # 由差到好
PHONE_DEVICES = {"android", "iphone"}


def worst(results):
    results = list(results)
    if not results:
        return "NOT_RUN"
    return min(results, key=RESULTS.index)


# ---------------------------------------------------------------- 计划项


@dataclass
class Item:
    id: str
    story: str
    criteria: str
    level: str
    scope: str
    section: str
    supplement: bool = False

    def slots(self) -> list[str]:
        return scope_slots(self.scope, self.id)


def scope_slots(scope: str, item_id: str = "") -> list[str]:
    """计划项的“范围”展开成要有结果的环境（cases/README.md §3.4）。"""
    s = scope.strip()
    slots: list[str] = []

    def add(*names):
        for n in names:
            if n not in slots:
                slots.append(n)

    if not s:
        add("Z1")
    if "全平台" in s:
        add(*ZONES)
    if "双 Zone" in s:
        add("Z1→Z2", "Z2→Z1")
    if "双链路" in s:
        add("Z1", "Z2")
    for z in re.findall(r"Z[1-5]", s):
        add(z)
    if "两台被控电脑" in s:
        add("被控电脑-Windows", "被控电脑-macOS")
    elif "被控电脑" in s:
        add("被控电脑-macOS" if item_id == "AI-21" else "被控电脑-Windows")
    if "迁移目标机" in s:
        add("迁移目标机")
    if "干净的 Linux" in s:
        add("干净的 Linux 机器")
    if "手机" in s:
        if not slots:
            add("Z1")
        add("手机")
    if not slots:
        add("Z1")
    return slots


def split_row(line: str) -> list[str]:
    cells = line.strip().strip("|").split("|")
    return [c.strip() for c in cells]


def parse_plan(path: Path = PLAN) -> dict[str, Item]:
    items: dict[str, Item] = {}
    section = ""
    header: list[str] | None = None
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.rstrip()
        if line.startswith("#"):
            section = line.lstrip("#").strip()
            header = None
            continue
        if not line.startswith("|"):
            header = None
            continue
        cells = split_row(line)
        if header is None:
            header = cells
            continue
        if set("".join(cells)) <= set("-: "):
            continue
        if "级别" not in header or "编号" not in header:
            continue
        row = dict(zip(header, cells))
        m = re.match(r"^((?:J|INS|AI|MSG|WS|FILE|SYS|SSO|HS)-\d{2})(\s*补)?$", row.get("编号", ""))
        if not m:
            continue
        items[m.group(1)] = Item(
            id=m.group(1),
            story=row.get("用户要办的事", ""),
            criteria=row.get("通过标准", ""),
            level=row.get("级别", ""),
            scope=row.get("范围", ""),
            section=section,
            supplement=bool(m.group(2)),
        )
    return items


# ---------------------------------------------------------------- 用例


@dataclass
class Case:
    id: str
    title: str
    file: str
    verifies: list[str] = field(default_factory=list)
    method: str = ""
    env: str = ""

    def slots(self, items: dict[str, Item]) -> list[str]:
        slots = env_slots(self.env)
        if slots:
            return slots
        main = self.verifies[0] if self.verifies else self.id.split(".")[0]
        return items[main].slots() if main in items else ["Z1"]

    @property
    def scripted(self) -> bool:
        return self.method.startswith("脚本")


def env_slots(env: str) -> list[str]:
    """用例“环境”字段里写到的环境；没写具体环境时返回空，由计划项的范围决定。"""
    s = env
    slots: list[str] = []

    def add(*names):
        for n in names:
            if n not in slots:
                slots.append(n)

    for a, b in re.findall(r"(Z[1-5])\s*→\s*(Z[1-5])", s):
        add(f"{a}→{b}")
    if "双 Zone" in s:
        add("Z1→Z2", "Z2→Z1")
    if "全平台" in s or re.search(r"Z1\s*[～~\-到至]\s*Z5", s):
        add(*ZONES)
    if "双链路" in s:
        add("Z1", "Z2")
    rest = re.sub(r"Z[1-5]\s*→\s*Z[1-5]", "", s)
    rest = re.sub(r"Z1\s*[～~\-到至]\s*Z5", "", rest)
    for z in re.findall(r"Z[1-5]", rest):
        add(z)
    for other in OTHER_SLOTS:
        if other in s:
            add(other)
    if "两台被控电脑" in s:
        add("被控电脑-Windows", "被控电脑-macOS")
    if "干净的 Linux" in s:
        add("干净的 Linux 机器")
    if slots == ["手机"]:
        slots.insert(0, "Z1")
    return slots


def parse_cases(cases_dir: Path = CASES_DIR) -> dict[str, Case]:
    cases: dict[str, Case] = {}
    dups: list[str] = []
    for path in sorted(cases_dir.glob("*.md")):
        if path.name == "README.md":
            continue
        current: Case | None = None
        for raw in path.read_text(encoding="utf-8").splitlines():
            m = CASE_HEAD_RE.match(raw)
            if m:
                current = Case(id=m.group(1), title=m.group(2).strip(), file=path.name)
                if current.id in cases:
                    dups.append(f"{current.id}（{cases[current.id].file} 和 {path.name}）")
                cases[current.id] = current
                continue
            if raw.startswith("## ") or raw.startswith("# "):
                current = None
                continue
            if current is None:
                continue
            fm = re.match(r"^-\s*(验证|方式|环境)：(.*)$", raw.strip())
            if not fm:
                continue
            key, value = fm.group(1), fm.group(2).strip()
            if key == "验证":
                current.verifies = [m.group(0) for m in ITEM_RE.finditer(value)]
            elif key == "方式":
                current.method = value
            else:
                current.env = value
    if dups:
        parse_cases.duplicates = dups  # type: ignore[attr-defined]
    return cases


def parse_specs(specs_dir: Path = SPECS_DIR) -> dict[str, list[str]]:
    found: dict[str, list[str]] = {}
    for path in sorted(specs_dir.rglob("*.spec.ts")):
        text = path.read_text(encoding="utf-8")
        for m in SPEC_TITLE_RE.finditer(text):
            found.setdefault(m.group(1), []).append(str(path.relative_to(PLAN_DIR)))
    return found


# ---------------------------------------------------------------- 命令：items、check


def cmd_items(args):
    items = parse_plan()
    if args.json:
        print(json.dumps([item.__dict__ | {"slots": item.slots()} for item in items.values()], ensure_ascii=False, indent=2))
        return 0
    for item in items.values():
        print(f"{item.id}\t{item.level}\t{'、'.join(item.slots())}\t{item.story[:40]}")
    levels = {lv: sum(1 for i in items.values() if i.level == lv) for lv in ("P0", "P1", "P2")}
    print(f"共 {len(items)} 项：" + "，".join(f"{k} {v}" for k, v in levels.items()), file=sys.stderr)
    return 0


def cmd_check(args):
    items = parse_plan()
    cases = parse_cases()
    specs = parse_specs()
    problems: list[str] = []
    for dup in getattr(parse_cases, "duplicates", []):
        problems.append(f"用例编号重复：{dup}")
    by_item: dict[str, list[Case]] = {i: [] for i in items}
    for case in cases.values():
        if not case.verifies:
            problems.append(f"{case.id}（{case.file}）没有“验证”字段")
            continue
        if not case.method:
            problems.append(f"{case.id}（{case.file}）没有“方式”字段")
        main = case.id.split(".")[0]
        if not case.id.startswith("SMOKE-") and case.verifies[0] != main:
            problems.append(f"{case.id}（{case.file}）的“验证”第一项应是主项 {main}")
        for item_id in case.verifies:
            if item_id not in items:
                problems.append(f"{case.id}（{case.file}）引用了不存在或已淘汰的计划项 {item_id}")
            else:
                by_item[item_id].append(case)
        if case.scripted and case.id not in specs:
            problems.append(f"{case.id}（{case.file}）方式是脚本，但 e2e/specs 里没有以这个编号开头的测试")
    for case_id, files in specs.items():
        if case_id not in cases:
            problems.append(f"{'、'.join(sorted(set(files)))} 里的测试 {case_id} 在 cases/ 里没有文档")
        elif not cases[case_id].scripted:
            problems.append(f"{case_id} 有脚本（{files[0]}），但文档的方式里没写“脚本”")
    missing = [i for i, cs in by_item.items() if not cs]
    for item_id in missing:
        problems.append(f"计划项 {item_id}（{items[item_id].level}）没有用例")
    methods: dict[str, int] = {}
    for case in cases.values():
        key = "脚本+人工" if case.scripted and "人工" in case.method else ("脚本" if case.scripted else ("Agent" if "Agent" in case.method else "人工"))
        methods[key] = methods.get(key, 0) + 1
    automated_items = {i for i, cs in by_item.items() if any(c.scripted for c in cs)}
    print(f"计划项 {len(items)} 条，有用例的 {len(items) - len(missing)} 条，其中有脚本用例的 {len(automated_items)} 条")
    print(f"用例 {len(cases)} 个：" + "，".join(f"{k} {v}" for k, v in sorted(methods.items())))
    print(f"脚本测试 {len(specs)} 个")
    if args.verbose:
        for item_id, cs in by_item.items():
            print(f"  {item_id}\t{items[item_id].level}\t" + "、".join(c.id for c in cs))
    if problems:
        print(f"\n发现 {len(problems)} 个问题：")
        for p in problems:
            print(f"- {p}")
        return 1
    print("没有问题")
    return 0


# ---------------------------------------------------------------- 命令：samples


def cmd_samples(args):
    if not MANIFEST.exists():
        print(f"没有 {MANIFEST}", file=sys.stderr)
        return 2
    manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    root = Path(args.dir).resolve()
    missing, present = [], 0
    for entry in manifest["files"]:
        path = root / entry["path"]
        ok = path.exists()
        if ok and entry.get("kind") == "dir":
            ok = path.is_dir() and any(path.iterdir())
        if ok and entry.get("minBytes") and path.is_file() and path.stat().st_size < entry["minBytes"]:
            ok = False
        if ok:
            present += 1
        else:
            missing.append(entry)
    print(f"样本 {len(manifest['files'])} 项，齐全 {present} 项，缺 {len(missing)} 项（{root}）")
    for entry in missing:
        how = entry.get("source", "")
        print(f"- {entry['path']}：{entry.get('what', '')}（来源：{how}）")
    # 真实素材缺了、用替代品顶上的：脚本能跑，但不能作发布结论
    record_file = root / "BUILD.json"
    record = json.loads(record_file.read_text(encoding="utf-8")) if record_file.exists() else {}
    stand_ins = [e for e in manifest["files"]
                 if e.get("source", "").startswith("real:") and "改用替代" in record.get(e["path"], "")]
    if stand_ins:
        print(f"\n用替代品顶上的真实素材 {len(stand_ins)} 项（只够调试，发布测试前换成真实的，放进 --real 目录重新准备）：")
        for entry in stand_ins:
            print(f"- {entry['path']}：{entry.get('what', '')}")
    return 0 if not missing and not stand_ins else 1


# ---------------------------------------------------------------- 命令：freeze


def sha256_of(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def cmd_freeze(args):
    run_dir = RUNS_DIR / args.run
    run_dir.mkdir(parents=True, exist_ok=True)
    out = run_dir / "freeze.json"
    if out.exists() and not args.force:
        print(f"{out} 已存在：冻结后不再替换安装包（计划 §4 步骤 1）。确实要重写用 --force", file=sys.stderr)
        return 1
    commits = {}
    for c in args.commit or []:
        name, _, sha = c.partition("=")
        commits[name] = sha
    installers = []
    for p in args.installer or []:
        path = Path(p)
        files = sorted(x for x in path.rglob("*") if x.is_file()) if path.is_dir() else [path]
        for f in files:
            print(f"sha256 {f} …", file=sys.stderr)
            installers.append({"file": f.name, "path": str(f.resolve()), "bytes": f.stat().st_size, "sha256": sha256_of(f)})
    data = {
        "run": args.run,
        "frozenAt": dt.datetime.now(dt.timezone.utc).isoformat(timespec="seconds"),
        "version": args.version or "",
        "commits": commits,
        "installers": installers,
        "online": {"channel": args.online_channel or "", "version": args.online_version or ""},
        "sn": args.sn or "",
        "note": args.note or "",
    }
    out.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"写入 {out.relative_to(PLAN_DIR)}：{len(installers)} 个安装包")
    return 0


# ---------------------------------------------------------------- 执行记录 manual.md


MANUAL_TEMPLATE_HEAD = """# 执行记录：{run}

- 被测版本：见 freeze.json
- 本次对外材料用到的旅程：
- 发布负责人：
- 测试负责人：

“本次对外材料用到的旅程”填编号（例如 J-01、J-18），这些旅程按 P0 判定（计划 §3.1）。

## 环境

“实际配置”写硬件、系统版本、系统语言、时区；“网络”写宽带类型（家用光纤、IPv6 IPoE、5G 家庭宽带、云主机……）、有没有公网 IPv4、到 SN 的延迟（测法见 environment.md §3）。

| 代号 | 地区 | 实际配置 | 网络 | 与计划 §5 不同的地方 |
| --- | --- | --- | --- | --- |
{env_rows}

## 用例结果

结果填 PASS、FAIL、INCONCLUSIVE、NOT_RUN；这个环境不适用的填 N/A（不参与结论）。脚本用例的“-”表示取脚本的结论；要改判（例如看过证据后给 REVIEW 下结论、确认失败是环境原因）就填上结论，在说明里写原因。证据写 runs/{run}/ 下的相对路径。

| 用例 | 环境 | 结果 | 证据 | 执行方式 | 执行人 | 说明 |
| --- | --- | --- | --- | --- | --- | --- |
"""

MANUAL_TEMPLATE_TAIL = """
## 计时

速度基线（计划 §5.5）的实测值和每条旅程的用时。脚本记下的计时会自动进报告，这里只填人工测的。

| 项目 | 环境 | 实测值 | 上一版本 | 说明 |
| --- | --- | --- | --- | --- |

## 无条件阻断

执行中发现计划 §3.3 的问题，不论哪一项，都记在这里。有一条就不发布。

| 发现 | 用例 | 证据 |
| --- | --- | --- |

## P1 签字

不是 PASS 的 P1 项，发布负责人逐项签字，并写对应的已知问题说明（计划 §3.4）。

| 计划项 | 签字人 | 已知问题说明 |
| --- | --- | --- |

## 沿用的结果

修复后重测时沿用上一个候选版本的结果（计划 §3.5）。

| 计划项 | 环境 | 结果 | 沿用自哪个版本 |
| --- | --- | --- | --- |
"""


def cmd_init_run(args):
    items = parse_plan()
    cases = parse_cases()
    run_dir = RUNS_DIR / args.run
    run_dir.mkdir(parents=True, exist_ok=True)
    out = run_dir / "manual.md"
    if out.exists() and not args.force:
        print(f"{out} 已存在，不覆盖（要重建用 --force）", file=sys.stderr)
        return 1
    rows = []
    for case in sorted(cases.values(), key=case_sort_key):
        method = "脚本" if case.scripted and "人工" not in case.method else case.method.split("（")[0]
        default = "-" if case.scripted else "NOT_RUN"
        for slot in case.slots(items):
            rows.append(f"| {case.id} | {slot} | {default} | | {method} | | |")
    env_rows = "\n".join(f"| {z} | | | | |" for z in ZONES + ["外网电脑", "手机", "被控电脑-Windows", "被控电脑-macOS", "迁移目标机", "干净的 Linux 机器", "升级机"])
    text = MANUAL_TEMPLATE_HEAD.format(run=args.run, env_rows=env_rows) + "\n".join(rows) + "\n" + MANUAL_TEMPLATE_TAIL
    out.write_text(text, encoding="utf-8")
    (run_dir / "evidence").mkdir(exist_ok=True)
    print(f"写入 {out.relative_to(PLAN_DIR)}：{len(rows)} 行")
    return 0


DOMAIN_ORDER = ["SMOKE", "J", "INS", "AI", "MSG", "WS", "FILE", "SYS", "SSO", "HS"]


def case_sort_key(case: Case):
    prefix = case.id.split("-")[0]
    nums = [int(x) if x.isdigit() else 0 for x in re.findall(r"\d+", case.id)]
    return (DOMAIN_ORDER.index(prefix) if prefix in DOMAIN_ORDER else 99, nums, case.id)


def item_sort_key(item_id: str):
    prefix, num = item_id.split("-")
    return (DOMAIN_ORDER.index(prefix) if prefix in DOMAIN_ORDER else 99, int(num))


def read_sections(path: Path) -> dict[str, list[dict[str, str]]]:
    """manual.md 里每个二级标题下第一张表的行。"""
    sections: dict[str, list[dict[str, str]]] = {}
    meta: dict[str, str] = {}
    name = ""
    header: list[str] | None = None
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if line.startswith("## "):
            name = line[3:].strip()
            header = None
            sections.setdefault(name, [])
            continue
        m = re.match(r"^-\s*([^：]+)：(.*)$", line)
        if not name and m:
            meta[m.group(1).strip()] = m.group(2).strip()
        if not line.startswith("|"):
            header = None if line else header
            continue
        cells = split_row(line)
        if header is None:
            header = cells
            continue
        if set("".join(cells)) <= set("-: "):
            continue
        if name:
            sections[name].append(dict(zip(header, cells)))
    sections["__meta__"] = [meta]
    return sections


# ---------------------------------------------------------------- 命令：report


@dataclass
class Result:
    case: str
    slot: str
    result: str
    evidence: str = ""
    method: str = ""
    note: str = ""
    source: str = ""
    device: str = ""
    at: str = ""


def load_auto(run_dir: Path, cases: dict[str, Case], items: dict[str, Item], na: set[tuple[str, str]]) -> tuple[list[Result], list[dict]]:
    latest: dict[tuple[str, str, str], tuple[str, Result]] = {}
    timings: list[dict] = []
    for path in sorted((run_dir / "auto").glob("*.json")):
        data = json.loads(path.read_text(encoding="utf-8"))
        for row in data.get("rows", []):
            case = cases.get(row["case"])
            # 升级机、迁移来源这些机器在 release.env.json 里配了 slot：结论记到计划的环境上
            here = row.get("slot") or row["zone"]
            if row.get("device") in PHONE_DEVICES:
                slot = "手机"
            elif case and any("→" in s for s in case.slots(items)):
                slot = f"{here}→{row.get('peerSlot') or row.get('peer') or here}"
            else:
                slot = here
            if row.get("result") == "NA":
                na.add((row["case"], slot))
                continue
            note = row.get("reason") or ""
            if row["result"] == "REVIEW":
                note = "待复核：" + "；".join(row.get("review") or [])
            if row["result"] == "FAIL" and row.get("error"):
                note = row["error"].splitlines()[0][:200]
            res = Result(
                case=row["case"], slot=slot, result=row["result"], evidence="；".join(row.get("evidence", [])[:4]),
                method="脚本", note=note, source=path.name, device=row.get("device", ""), at=row.get("startedAt", ""),
            )
            key = (row["case"], slot, res.device)
            if key not in latest or latest[key][0] <= res.at:
                latest[key] = (res.at, res)
            for t in row.get("timings", []):
                timings.append({"case": row["case"], "slot": slot, "device": res.device, **t})
    return [r for _, r in latest.values()], timings


def normalize(result: str) -> str:
    r = result.strip().upper().replace(" ", "_")
    return "INCONCLUSIVE" if r == "REVIEW" else r


def cmd_report(args):
    items = parse_plan()
    cases = parse_cases()
    run_dir = RUNS_DIR / args.run
    if not run_dir.exists():
        print(f"没有 {run_dir}", file=sys.stderr)
        return 2
    freeze = json.loads((run_dir / "freeze.json").read_text(encoding="utf-8")) if (run_dir / "freeze.json").exists() else {}
    manual_path = run_dir / "manual.md"
    sections = read_sections(manual_path) if manual_path.exists() else {"__meta__": [{}]}
    meta = sections["__meta__"][0]
    promoted = {m.group(0) for m in ITEM_RE.finditer(meta.get("本次对外材料用到的旅程", ""))}

    na: set[tuple[str, str]] = set()
    auto, timings = load_auto(run_dir, cases, items, na)
    # (case, slot) → 结果：同一环境多种访问端取最差，manual.md 的记录覆盖脚本的结论
    by_case_slot: dict[tuple[str, str], list[Result]] = {}
    for r in auto:
        by_case_slot.setdefault((r.case, r.slot), []).append(r)
    for row in sections.get("用例结果", []):
        case_id, slot, result = row.get("用例", ""), row.get("环境", ""), row.get("结果", "")
        if not case_id or not result or result == "-":
            continue
        if result.upper() in ("N/A", "NA"):
            by_case_slot.pop((case_id, slot), None)
            na.add((case_id, slot))
            continue
        by_case_slot[(case_id, slot)] = [Result(case=case_id, slot=slot, result=normalize(result), evidence=row.get("证据", ""),
                                               method=row.get("执行方式", ""), note=row.get("说明", ""), source="manual.md")]

    retained = {(row.get("计划项", ""), row.get("环境", "")): row for row in sections.get("沿用的结果", []) if row.get("计划项")}
    signed = {row.get("计划项", ""): row for row in sections.get("P1 签字", []) if row.get("签字人")}
    blockers = [row for row in sections.get("无条件阻断", []) if row.get("发现")]

    lines_detail: list[str] = []
    item_result: dict[str, str] = {}
    item_notes: dict[str, str] = {}
    for item_id in sorted(items, key=item_sort_key):
        item = items[item_id]
        related = [c for c in cases.values() if item_id in c.verifies]
        slots = item.slots()
        for c in related:
            if c.verifies and c.verifies[0] == item_id:
                slots += [s for s in c.slots(items) if s not in slots]
        slot_results: list[str] = []
        for slot in slots:
            if (item_id, slot) in retained:
                row = retained[(item_id, slot)]
                res = normalize(row.get("结果", "NOT_RUN"))
                slot_results.append(res)
                lines_detail.append(f"| {item_id} | {slot} | 沿用 | {res} | 沿用自 {row.get('沿用自哪个版本', '')} | | |")
                continue
            cases_here = [c for c in related if slot in c.slots(items)]
            if not cases_here:
                slot_results.append("NOT_RUN")
                lines_detail.append(f"| {item_id} | {slot} | （没有覆盖这个环境的用例） | NOT_RUN | | | |")
                continue
            for case in cases_here:
                results = by_case_slot.get((case.id, slot), [])
                if not results and (case.id, slot) in na:
                    lines_detail.append(f"| {item_id} | {slot} | {case.id} | N/A | | | 这个环境不适用 |")
                    continue
                if not results:
                    slot_results.append("NOT_RUN")
                    lines_detail.append(f"| {item_id} | {slot} | {case.id} | NOT_RUN | | | |")
                    continue
                res = worst(normalize(r.result) for r in results)
                slot_results.append(res)
                ev = "；".join(r.evidence for r in results if r.evidence)
                note = "；".join(f"{r.device}: {r.note}" if r.device and r.note else r.note for r in results if r.note)
                how = "、".join(sorted({(r.method or "") + (f"（{r.device}）" if r.device else "") for r in results}))
                lines_detail.append(f"| {item_id} | {slot} | {case.id} | {res} | {cell(ev)} | {cell(how)} | {cell(note)} |")
        item_result[item_id] = worst(slot_results)

    def level_of(item_id: str) -> str:
        return "P0" if item_id in promoted else items[item_id].level

    summary = {lv: {r: 0 for r in RESULTS} for lv in ("P0", "P1", "P2")}
    for item_id, res in item_result.items():
        summary.setdefault(level_of(item_id), {r: 0 for r in RESULTS})[res] += 1
    p0_bad = [i for i, r in item_result.items() if level_of(i) == "P0" and r != "PASS"]
    p1_unsigned = [i for i, r in item_result.items() if level_of(i) == "P1" and r != "PASS" and i not in signed]
    can_release = not p0_bad and not blockers and not p1_unsigned

    out: list[str] = []
    out.append(f"# 发布前测试报告：{args.run}\n")
    out.append("## 被测版本\n")
    if freeze:
        out.append(f"- CI 运行编号：{freeze.get('run', args.run)}")
        if freeze.get("version"):
            out.append(f"- 版本：{freeze['version']}")
        for name, sha in freeze.get("commits", {}).items():
            out.append(f"- {name}：{sha}")
        if freeze.get("sn"):
            out.append(f"- SN 环境：{freeze['sn']}")
        if freeze.get("online", {}).get("version"):
            out.append(f"- 在线安装通道：{freeze['online'].get('channel', '')} {freeze['online']['version']}")
        out.append(f"- 冻结时间：{freeze.get('frozenAt', '')}\n")
        if freeze.get("installers"):
            out.append("| 安装包 | 字节数 | sha256 |\n| --- | --- | --- |")
            for x in freeze["installers"]:
                out.append(f"| {x['file']} | {x['bytes']} | `{x['sha256']}` |")
            out.append("")
    else:
        out.append("没有 freeze.json：先运行 `rtp.py freeze`。\n")

    out.append("## 环境\n")
    env_cols = ("地区", "实际配置", "网络", "与计划 §5 不同的地方")
    env_rows = [r for r in sections.get("环境", []) if any(r.get(c) for c in env_cols)]
    if env_rows:
        out.append("| 代号 | " + " | ".join(env_cols) + " |\n| --- |" + " --- |" * len(env_cols))
        for r in env_rows:
            out.append(f"| {r.get('代号', '')} | " + " | ".join(cell(r.get(c, '')) for c in env_cols) + " |")
    else:
        out.append("manual.md 里还没有填环境。")
    out.append("")

    out.append("## 结论\n")
    out.append(f"- 按计划 §3.4 的三条，本报告的判定：**{'可以发布' if can_release else '不发布'}**")
    out.append(f"  - P0 项全部 PASS：{'是' if not p0_bad else '否，' + '、'.join(sorted(p0_bad, key=item_sort_key))}")
    out.append(f"  - 没有计划 §3.3 的问题：{'是' if not blockers else '否，' + str(len(blockers)) + ' 条'}")
    out.append(f"  - 不是 PASS 的 P1 项都已签字：{'是' if not p1_unsigned else '否，未签字 ' + '、'.join(sorted(p1_unsigned, key=item_sort_key))}")
    if promoted:
        out.append(f"- 本次对外材料用到、按 P0 判定的旅程：{'、'.join(sorted(promoted, key=item_sort_key))}")
    out.append(f"- 发布负责人：{meta.get('发布负责人', '')}　签字：")
    out.append("")

    out.append("## 汇总\n")
    out.append("| 级别 | PASS | FAIL | INCONCLUSIVE | NOT_RUN |\n| --- | --- | --- | --- | --- |")
    for lv in ("P0", "P1", "P2"):
        s = summary[lv]
        out.append(f"| {lv} | {s['PASS']} | {s['FAIL']} | {s['INCONCLUSIVE']} | {s['NOT_RUN']} |")
    out.append("")

    out.append("## 没通过的项\n")
    bad = [i for i in sorted(item_result, key=item_sort_key) if item_result[i] != "PASS"]
    if bad:
        out.append("| 编号 | 级别 | 结果 | 处理方式 |\n| --- | --- | --- | --- |")
        for i in bad:
            how = f"签字接受（{signed[i].get('签字人', '')}）：{signed[i].get('已知问题说明', '')}" if i in signed else ""
            out.append(f"| {i} | {level_of(i)} | {item_result[i]} | {cell(how)} |")
    else:
        out.append("全部通过。")
    out.append("")
    if blockers:
        out.append("### 无条件阻断\n")
        out.append("| 发现 | 用例 | 证据 |\n| --- | --- | --- |")
        for b in blockers:
            out.append(f"| {cell(b.get('发现', ''))} | {b.get('用例', '')} | {cell(b.get('证据', ''))} |")
        out.append("")

    out.append("## 沿用的结果\n")
    if retained:
        out.append("| 计划项 | 环境 | 结果 | 沿用自哪个版本 |\n| --- | --- | --- | --- |")
        for (i, slot), r in retained.items():
            out.append(f"| {i} | {slot} | {r.get('结果', '')} | {r.get('沿用自哪个版本', '')} |")
    else:
        out.append("没有。")
    out.append("")

    out.append("## 计时\n")
    manual_timings = [r for r in sections.get("计时", []) if r.get("项目")]
    if timings or manual_timings:
        out.append("| 项目 | 用例 | 环境 | 实测值 | 说明 |\n| --- | --- | --- | --- | --- |")
        for t in timings:
            extra = {k: v for k, v in t.items() if k not in ("case", "slot", "device", "label", "ms")}
            out.append(f"| {t.get('label', '')} | {t['case']} | {t['slot']}（{t['device']}） | {t.get('ms', 0) / 1000:.1f} s | {cell(json.dumps(extra, ensure_ascii=False) if extra else '')} |")
        for r in manual_timings:
            out.append(f"| {r.get('项目', '')} | | {r.get('环境', '')} | {r.get('实测值', '')} | 上一版本 {r.get('上一版本', '')}；{cell(r.get('说明', ''))} |")
    else:
        out.append("没有记录。")
    out.append("")

    out.append("## 音色样本\n")
    voice_dir = run_dir / "evidence" / "AI-52"
    voice_files = sorted(p for p in voice_dir.rglob("*") if p.is_file()) if voice_dir.exists() else []
    if voice_files:
        for p in voice_files:
            out.append(f"- {p.relative_to(run_dir)}")
    else:
        out.append("evidence/AI-52/ 下还没有本人的录音和合成的音频。")
    out.append("")

    out.append("## 逐项结果\n")
    out.append("| 编号 | 级别 | 结论 |\n| --- | --- | --- |")
    for i in sorted(item_result, key=item_sort_key):
        out.append(f"| {i} | {level_of(i)} | {item_result[i]} |")
    out.append("")
    out.append("### 明细\n")
    out.append("| 计划项 | 环境 | 用例 | 结果 | 证据 | 执行方式 | 说明 |\n| --- | --- | --- | --- | --- | --- | --- |")
    out.extend(lines_detail)
    out.append("")

    report = run_dir / "report.md"
    report.write_text("\n".join(out), encoding="utf-8")
    print(f"写入 {report.relative_to(PLAN_DIR)}：{'可以发布' if can_release else '不发布'}；" + "，".join(
        f"{lv} " + "/".join(str(summary[lv][r]) for r in RESULTS) for lv in ("P0", "P1", "P2")) + "（FAIL/INCONCLUSIVE/NOT_RUN/PASS）")
    return 0


def cell(text: str) -> str:
    return (text or "").replace("|", "\\|").replace("\n", " ")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("items", help="列出计划项")
    p.add_argument("--json", action="store_true")
    p.set_defaults(func=cmd_items)
    p = sub.add_parser("check", help="检查用例覆盖")
    p.add_argument("-v", "--verbose", action="store_true")
    p.set_defaults(func=cmd_check)
    p = sub.add_parser("samples", help="检查样本集是否齐全")
    p.add_argument("--dir", default=str(PLAN_DIR / "samples" / "data"))
    p.set_defaults(func=cmd_samples)
    p = sub.add_parser("freeze", help="记录被测版本")
    p.add_argument("--run", required=True, help="CI 运行编号，例如 20261202-172819")
    p.add_argument("--version", help="版本号，例如 0.7.0+build261202")
    p.add_argument("--commit", action="append", help="仓库=提交，例如 buckyos=main.d3e04c2b…，可重复")
    p.add_argument("--installer", action="append", help="安装包文件或目录，可重复")
    p.add_argument("--sn", help="使用的 SN 环境")
    p.add_argument("--online-channel", help="在线安装的入口")
    p.add_argument("--online-version", help="在线安装通道当前指向的版本")
    p.add_argument("--note")
    p.add_argument("--force", action="store_true")
    p.set_defaults(func=cmd_freeze)
    p = sub.add_parser("init-run", help="生成执行记录 manual.md")
    p.add_argument("--run", required=True)
    p.add_argument("--force", action="store_true")
    p.set_defaults(func=cmd_init_run)
    p = sub.add_parser("report", help="生成报告")
    p.add_argument("--run", required=True)
    p.set_defaults(func=cmd_report)
    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
