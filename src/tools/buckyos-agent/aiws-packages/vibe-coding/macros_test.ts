import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { Bench, type Row, sh } from "./macros_testkit.ts";
import { assets, macroOps, macros } from "./src/macros.mjs";
import { legacyTask } from "./src/legacy.mjs";
import { workspace } from "./src/seed.mjs";
import {
  answerOf,
  configuration,
  deliveryList,
  expand,
  finalCheck,
  issueText,
  nextTodo,
  planOf,
  platform,
  readPlan,
  repoPath,
  stamp,
  validRef,
} from "./src/workflow.mjs";

const APP = "acme/workbench-app", SDK = "acme/workbench-sdk";
const check = "#!/bin/sh\nset -e\ngrep -q ok app.txt\n";
const joint = '#!/bin/sh\nset -e\n[ "$(cat version.txt)" = "$(cat ../sdk/version.txt)" ]\n';

async function bench() {
  const b = await Bench.start();
  await b.repo(APP, "main", { "app.txt": "ok\n", "version.txt": "1\n", "README.md": "# app\n", ".aiws/verify.sh": check, ".aiws/integration.sh": joint });
  await b.repo(SDK, "dev", { "app.txt": "ok\n", "version.txt": "1\n", ".aiws/verify.sh": check });
  b.tables.repos = [
    { _id: "app", 仓库: "app", "GitHub URL": "https://github.com/" + APP + ".git", 目标分支: "main", "主 Issue": true },
    { _id: "sdk", 仓库: "sdk", "GitHub URL": "https://github.com/" + SDK, 目标分支: "dev" },
    { _id: "demo", 仓库: "demo", "GitHub URL": "https://github.com/buckyos/buckyos", 目标分支: "main", 样例: true },
  ];
  b.tables.policy = [{ _id: "policy", 工作区: "Bench", "自动同步 Issue": true, "草稿 PR": false, 版本: "1.0.0" }];
  b.tables.templates = [{ _id: "step", 操作: "执行下一项", 提示词: "做「{{任务}}」，仓库 {{仓库}}，分支 {{分支}}，环境 {{开发环境}}" }];
  return b;
}

function requirement(b: Bench, more: Row = {}) {
  const item = { _id: "need1", 编号: "REQ-1", 标题: "导出日志", 类型: "需求", 阶段: "需求文档", 文档: "doc-need1", 来源: "note1", 标识: "need1", ...more };
  b.tables.items.push(item);
  b.docs["doc-need1"] = "# 导出日志\n\n- 能导出\n";
  return item;
}

function todo(id: string, order: string, repo: string, branch: string, more: Row = {}) {
  return {
    _id: id,
    需求: "need1",
    任务: id,
    状态: "待办",
    顺序: order,
    仓库: repo,
    分支: branch,
    命令提示词: "做「{{任务}}」，仓库 {{仓库}}，分支 {{分支}}，环境 {{开发环境}}",
    ...more,
  };
}

const github = (b: Bench) => b.calls.filter((c) => c.alias === "github").map((c) => c.action);
const writes = ["push", "issue", "propose", "review"];

async function step(b: Bench, id: string, files: Row, answer: Row = { status: "done", summary: "改好了 " + id }, params: Row = {}) {
  await b.agent({ files, answer });
  await b.run("step", { todo: id, ...params });
  return b.find("plan", { _id: id });
}

Deno.test("New workspaces start with defaults and empty task, intent and repository data", () => {
  const ops: Row[] = workspace.commits.flatMap(({ operations }) => operations);
  const inserts = ops.filter((op) => op.op === "table.insert_records");
  assert.deepEqual(inserts.map((op) => op.source_id).sort(), ["policy-data", "templates-data"]);
  assert.ok(ops.some((op) => op.entity_id === "task-card"));
  assert.ok(ops.some((op) => op.entity_id === "req-docs"));
  assert.equal(ops.some((op) => op.parent_id === "req-docs" || op.payload?.config?.instance), false);
  assert.equal(ops.some((op) => op.type_id === "buckyos.annotation" || op.payload?.view?.type === "connector"), false);
});

Deno.test("Repository settings refuse what is not a plain GitHub repository or a safe branch", () => {
  const row = { 仓库: "os", "GitHub URL": "https://github.com/acme/os.git/", 目标分支: "main", "主 Issue": true };
  const policy = [{ "自动同步 Issue": true }];
  assert.equal(configuration([row], policy).primary.path, "acme/os");
  for (
    const url of [
      "https://github.com.example.org/acme/os",
      "https://me:token@github.com/acme/os",
      "http://github.com/acme/os",
      "https://gitlab.com/acme/os",
      "https://github.com/acme",
    ]
  ) {
    assert.throws(() => repoPath(url), Error);
  }
  assert.throws(() => configuration([row, { ...row, 仓库: "two" }], policy), /重复/);
  assert.throws(() => configuration([row, { ...row, 仓库: "two", "GitHub URL": "https://github.com/acme/two" }], policy), /只能指定一个/);
  assert.throws(() => configuration([{ ...row, "主 Issue": false }], policy), /勾选一个/);
  assert.throws(() => configuration([{ ...row, 样例: true }], policy, true), /还没有自己的仓库/);
  for (const ref of ["-x", "a..b", "a//b", "a/", "x.lock", "a b", "中文", "/a", "a/.b", ""]) assert.equal(validRef(ref), false, ref);
  for (const ref of ["main", "feat/x-1", "release/v0.7.2"]) assert.equal(validRef(ref), true, ref);
});

Deno.test("The plan gives each task one repository, one branch and one known system", () => {
  const config = configuration([
    { 仓库: "os", "GitHub URL": "https://github.com/acme/os", 目标分支: "main", "主 Issue": true },
    { 仓库: "sdk", "GitHub URL": "https://github.com/acme/sdk", 目标分支: "dev" },
  ], [{}]);
  const a = todo("a", "b", "os", "feat/a"), b = todo("b", "a", "sdk", "feat/a", { 状态: "已完成" });
  assert.equal(nextTodo(readPlan(config, [a, b])).id, "a");
  assert.deepEqual(readPlan(config, [{ ...a, 顺序: "a" }, { ...b, _id: "0" }]).map((t) => t.id), ["0", "a"]);
  assert.throws(() => readPlan(config, [a, { ...a, _id: "c" }]), /占用/);
  assert.throws(() => readPlan(config, [{ ...a, 仓库: "os,sdk" }]), /一个已配置的仓库/);
  assert.throws(() => readPlan(config, [{ ...a, 分支: "main" }]), /独立开发分支/);
  assert.throws(() => readPlan(config, [{ ...a, 开发环境: "BeOS" }]), /无法识别/);
  assert.deepEqual(["", "OSX", "macOS", "OSX / macOS", "Win", "linux", "?"].map(platform), ["linux", "macos", "macos", "macos", "windows", "linux", null]);
  assert.equal(expand("{{任务}} {{ 任务 }} {{其它}}", { 任务: "a {{其它}}" }), "a {{其它}} a {{其它}} {{其它}}");
  assert.deepEqual(planOf([a, { ...a, 需求: "x" }], "need1").map((r) => r._id), ["a"]);
});

Deno.test("The Issue text stands on its own outside the workspace", () => {
  const text = issueText({
    item: { 编号: "REQ-1", 标题: "日志带版本号" },
    doc: "# 日志带版本号\n\n见 [便签](entity:n1)。\n\n### 验收条件\n\n- 一致\n\n```sh\n# 注释\n```\n\n**来源　**[便签](entity:n1)",
    sources: [{ label: "便签", note: true }, {
      label: "app#7　导出日志",
      issue: { "Issue 地址": "https://github.com/acme/workbench-app/issues/7", 标题: "导出日志" },
    }],
    check: { 环境: "DV", 运行: "run_1" },
    todos: [{ repo: { path: APP }, branch: "feat/x", head: "a".repeat(40) }],
  });
  assert.equal(
    text,
    "## 需求\n\nREQ-1　日志带版本号\n\n见 便签。\n\n### 验收条件\n\n- 一致\n\n```sh\n# 注释\n```\n\n## 来源\n\n- https://github.com/acme/workbench-app/issues/7　导出日志\n- 工作区里的 1 条便签\n\n## 联合验证\n\n通过，环境 DV，记录 run_1\n\n## 提交\n\n- acme/workbench-app `feat/x` " +
      "a".repeat(40),
  );
});

Deno.test("Answers and digests survive the text around them", () => {
  assert.deepEqual(answerOf('说明 {x}\n```json\n{"status":"done","summary":"a } \\" {b"}\n```\n完成。'), { status: "done", summary: 'a } " {b' });
  assert.equal(answerOf("没有结果"), null);
  assert.equal(stamp("- **能导出**\n"), stamp("* 能导出"));
  assert.notEqual(stamp("能导出 1"), stamp("能导出 2"));
});

Deno.test("The OOD1 check tells the problems apart and never writes", async () => {
  const b = await bench();
  try {
    const state = async (change?: (s: Row) => void) => {
      if (change) await b.github(change);
      await b.run("gh-status");
      return Object.fromEntries(b.tables.checks.map((row) => [row.仓库, row.状态]));
    };
    assert.deepEqual(await state(), { app: "正常", sdk: "正常" });
    const app = b.find("checks", { 仓库: "app" });
    assert.match(app.目标分支提交, /^[0-9a-f]{40}$/);
    assert.deepEqual([app.账号, app.写权限, app.设备], ["bench-bot", "待验证", "OOD1"]);
    assert.deepEqual(await state((s) => s.repos[SDK].hidden = true), { app: "正常", sdk: "仓库不可见" });
    assert.deepEqual(await state((s) => Object.assign(s.repos[SDK], { hidden: false, permission: "READ" })), { app: "正常", sdk: "只读" });
    assert.deepEqual(await state((s) => s.repos[APP].issues_on = false), { app: "不能交付", sdk: "只读" });
    b.tables.repos[1].目标分支 = "gone";
    assert.equal((await state()).sdk, "分支不存在");
    b.tables.policy[0]["GitHub 账号"] = "someone";
    assert.deepEqual(await state(), { app: "不能交付", sdk: "分支不存在" });
    assert.deepEqual(await state((s) => s.login = ""), { app: "未登录", sdk: "未登录" });
    assert.ok(!JSON.stringify(b.tables).includes("gho_"));
    assert.ok(!github(b).some((action) => writes.includes(action)));
  } finally {
    await b.close();
  }
});

Deno.test("Issues arrive once per repository and number, and keep what people wrote", async () => {
  const b = await bench();
  const issue = (number: number, title: string, updated: string, more: Row = {}) => ({
    number,
    title,
    state: "open",
    updated,
    body: "正文",
    author: "dev",
    ...more,
  });
  try {
    await b.github((s: Row) => {
      s.repos[APP].issues = [
        issue(1, "日志", "2026-01-01T00:00:00Z"),
        issue(2, "是 PR", "2026-01-02T00:00:00Z", { pull: true }),
        issue(3, "自动创建", "2026-01-03T00:00:00Z", { body: "x <!-- aiws:delivery abc -->" }),
      ];
      s.repos[SDK].issues = [issue(1, "同号", "2026-01-01T00:00:00Z")];
    });
    await b.run("sync");
    assert.deepEqual(b.tables.inbox.map((r) => [r.仓库, r.编号, r.标题, r.处理]), [["app", 1, "日志", "待整理"], ["sdk", 1, "同号", "待整理"]]);
    assert.equal(b.find("sync", { 仓库: "app" }).已同步到, "2026-01-03T00:00:00Z");
    Object.assign(b.tables.inbox[0], { 人工补充: "要导出 CSV", 处理: "已规划" });
    await b.run("sync");
    assert.equal(b.tables.inbox.length, 2);
    assert.equal(b.find("sync", { 仓库: "app" }).上次结果, "新增 0 · 更新 0");
    await b.github((s: Row) => s.repos[APP].issues.push(issue(4, "晚几秒才列出", "2026-01-02T23:59:55Z")));
    await b.run("sync");
    assert.equal(b.tables.inbox.pop()!.标题, "晚几秒才列出");
    assert.equal(b.find("sync", { 仓库: "app" }).已同步到, "2026-01-03T00:00:00Z");
    await b.github((s: Row) => s.repos[APP].issues.pop());

    await b.github((s: Row) => {
      Object.assign(s.repos[APP].issues[0], { title: "日志导出", state: "closed", updated: "2026-01-05T00:00:00Z" });
      s.repos[SDK].hidden = true;
    });
    await b.run("sync", {}, { schedule: true });
    assert.deepEqual([b.tables.inbox[0].标题, b.tables.inbox[0]["GitHub 状态"], b.tables.inbox[0].人工补充, b.tables.inbox[0].处理], [
      "日志导出",
      "closed",
      "要导出 CSV",
      "已规划",
    ]);
    const failed = b.find("sync", { 仓库: "sdk" });
    assert.match(failed.问题, /不可见/);
    assert.equal(failed.已同步到, "2026-01-01T00:00:00Z");
    await b.github((s: Row) => {
      s.repos[SDK].hidden = false;
      s.repos[SDK].issues.push(issue(2, "恢复后", "2026-01-06T00:00:00Z"));
    });
    b.tables.policy[0]["自动同步 Issue"] = false;
    const before = b.calls.length;
    await b.run("sync", {}, { schedule: true });
    assert.equal(b.calls.length, before);
    await b.run("sync");
    assert.equal(b.tables.inbox.length, 3);
    assert.equal(b.find("sync", { 仓库: "sdk" }).问题, "");
  } finally {
    await b.close();
  }
});

Deno.test("Issue sync backfills a truncated 0.1.23 import and pages through tied timestamps", async () => {
  const b = await bench();
  const updated = "2026-03-01T00:00:00Z";
  const issues = Array.from({ length: 212 }, (_, i) => ({
    number: i + 1,
    title: "标题 " + i,
    updated,
    body: i === 100 ? "<!-- aiws:delivery abc -->" : "文".repeat(1200),
    pull: i === 99,
    author: "dev",
    state: i === 1 ? "closed" : "open",
  }));
  try {
    await b.github((s: Row) => s.repos[APP].issues = issues);
    const id = (await b.github()).repos[APP].id;
    b.tables.sync.push({ _id: "s", 仓库: "app", "仓库 ID": id, 已同步到: updated, 问题: "这次没有读完，下次从断点继续。" });
    b.tables.inbox.push({ _id: "i", 仓库: "app", "仓库 ID": id, 编号: 1, 标题: "旧", 人工补充: "保留", 处理: "已规划" });
    await b.run("sync");
    const calls = b.calls.filter((one) => one.params.repo === APP);
    assert.ok(calls.every((one) => !one.params.since));
    assert.ok(calls.length > 3 && calls.some((one) => one.params.offset === 100) && calls.some((one) => one.params.offset === 200));
    assert.deepEqual(b.tables.inbox.map((r) => r.编号), issues.filter((i) => ![2, 100, 101].includes(i.number)).map((i) => i.number));
    const note = b.tables.inbox[0];
    assert.deepEqual([note.标题, note.人工补充, note.处理], ["标题 0", "保留", "已规划"]);
    const row = b.find("sync", { 仓库: "app" });
    assert.deepEqual([row.上次结果, row.问题, row.续读位置, row.已同步到], ["新增 208 · 更新 1", "", "", updated]);
    await b.github((s: Row) => s.repos[APP].issues[0].state = "closed");
    await b.run("sync");
    assert.equal(note["GitHub 状态"], "closed");
    assert.equal(row.问题, "");
    assert.equal(row.上次结果, "新增 1 · 更新 1");
    await b.run("sync");
    assert.equal(row.上次结果, "新增 0 · 更新 0");
    assert.equal(b.tables.inbox.length, 210);
  } finally {
    await b.close();
  }
});

Deno.test("Issue sync keeps a fixed query across failure and resumes after filtered rows", async () => {
  const b = await bench();
  const updated = "2026-03-02T00:00:00Z";
  const old = "2026-03-01T00:00:00Z";
  try {
    const id = (await b.github()).repos[APP].id;
    b.tables.sync.push({ _id: "s", 仓库: "app", "仓库 ID": id, 已同步到: old });
    await b.github((s: Row) => {
      s.repos[APP].issues = Array.from({ length: 200 }, (_, i) => ({
        number: i + 1, title: "标题", updated, author: "dev", body: "正文", state: "open", pull: i % 2 === 0,
      }));
    });
    const job = b.job.bind(b);
    b.job = (alias, request, started) => {
      if (request.args.repo === APP && request.args.offset === 100) {
        return Promise.resolve({ ok: false, error: { code: "JOB_FAILED", message: "连接中断" } });
      }
      return job(alias, request, started);
    };
    await b.run("sync");
    const row = b.find("sync", { 仓库: "app" });
    assert.match(row.问题, /连接中断/);
    assert.deepEqual([row.已同步到, JSON.parse(row.续读位置).offset, b.tables.inbox.length], [old, 100, 50]);
    assert.equal(b.find("sync", { 仓库: "sdk" }).问题, "");
    b.job = job;
    await b.run("sync", {}, { schedule: true });
    const queries = b.calls.filter((c) => c.params.repo === APP).map((c) => c.params);
    assert.ok(queries.every((q) => q.since === "2026-02-28T23:59:00Z"));
    assert.deepEqual(queries.map((q) => q.offset), [0, 100, 100, 200]);
    assert.deepEqual([row.问题, row.续读位置, row.已同步到, b.tables.inbox.length], ["", "", updated, 100]);
  } finally {
    await b.close();
  }
});

Deno.test("Issue sync continues a large open-only import at the byte limit, even inside a page", async () => {
  const b = await bench();
  const updated = "2026-03-03T00:00:00Z";
  try {
    b.tables.repos = b.tables.repos.slice(0, 1);
    const entries = Array.from({ length: 251 }, (_, i) => ({
      number: i + 1, title: "大条目", body: "文".repeat(6000), author: "dev", updated, state: "open",
    }));
    await b.github((s: Row) => s.repos[APP].issues = entries);
    await b.run("sync");
    const row = b.find("sync", { 仓库: "app" });
    const count = b.tables.inbox.length;
    assert.ok(count > 200 && count < entries.length);
    assert.match(row.问题, /尚未读完/);
    assert.deepEqual([row.已同步到, JSON.parse(row.续读位置).offset], ["", count]);
    const next = b.calls.length;
    await b.run("sync");
    assert.equal(b.calls[next].params.offset, count);
    assert.ok(b.calls.every((one) => !one.params.since));
    assert.deepEqual(b.tables.inbox.map((r) => r.编号), entries.map((i) => i.number));
    assert.deepEqual([row.问题, row.续读位置, row.已同步到], ["", "", updated]);
  } finally {
    await b.close();
  }
});

Deno.test("Scattered intents become candidates that only name their own sources", async () => {
  const b = await bench();
  try {
    b.notes = { note1: { body: "导出日志" }, note2: { body: "还要时间戳", target: { entity_id: "note1" } }, note3: { body: "已经规划" } };
    b.tables.items.push({ _id: "old", 类型: "需求", 标题: "旧需求", 来源: "note3" });
    b.tables.inbox = [{ _id: "i1", 仓库: "app", 编号: 1, 标题: "日志", 正文: "正文", 处理: "待整理", "GitHub 状态": "open" }, {
      _id: "i2",
      仓库: "app",
      编号: 2,
      标题: "不要",
      处理: "不处理",
    }];
    await b.agent({
      answer: {
        requirements: [{ title: "导出日志", sources: ["note1", "i1"], body: "做", acceptance: ["能导出"], questions: [] }, {
          title: "编造",
          sources: ["note9"],
          body: "",
        }],
      },
    });
    await b.run("draft", { prompt: "整理" });
    assert.deepEqual(b.tables.candidates.map((c) => [c.标题, c.来源, c.决定]), [["导出日志", "note1,i1", "待决定"]]);
    const [{ prompt, args }] = await b.prompts();
    assert.ok(prompt.includes("还要时间戳") && !prompt.includes("已经规划") && !prompt.includes("不要\n"));
    assert.ok(args.includes("read-only"));
    assert.match(b.tables.log[0].报告, /note9/);
    await assert.rejects(b.run("draft", { prompt: "整理" }), /没有待整理/);
  } finally {
    await b.close();
  }
});

Deno.test("A revision and a plan wait for a person and leave the branches alone", async () => {
  const b = await bench();
  try {
    requirement(b);
    await b.agent({ answer: { document: "# 导出日志\n\n- 能导出 CSV\n", changes: ["补充格式"], questions: [] } });
    await b.run("plan", { need: "need1", prompt: "修订《{{需求}}》", hint: "要 CSV" });
    const revision = b.tables.candidates[0];
    assert.deepEqual([revision.类型, revision.需求, revision.原文摘要], ["修订", "need1", stamp(b.docs["doc-need1"])]);
    assert.ok(b.docs["doc-need1"].endsWith("- 能导出\n"));

    const bad = { plan: [{ title: "改两个仓库", repo: "app,sdk", branch: "feat/x", os: "linux" }] };
    await b.agent({ answer: bad });
    await assert.rejects(b.run("develop", { need: "need1", prompt: "拆分" }), /一个已配置的仓库/);
    await b.agent({ answer: { plan: [{ title: "目标分支", repo: "app", branch: "main" }] } });
    await assert.rejects(b.run("develop", { need: "need1", prompt: "拆分" }), /独立开发分支/);
    await b.agent({
      tool: "claude",
      answer: {
        plan: [{ title: "应用", repo: "app", branch: "feat/log", os: "linux", prompt: "注意编码", checks: "sh .aiws/verify.sh" }, {
          title: "SDK",
          repo: "sdk",
          branch: "feat/log",
          os: "windows",
        }],
      },
    });
    await b.run("develop", { need: "need1", prompt: "拆分", tool: "claude" });
    assert.deepEqual(b.tables.plan.map((r) => [r.任务, r.仓库, r.开发环境, r.状态, r.执行状态]), [["应用", "app", "Linux", "待办", "待批准"], [
      "SDK",
      "sdk",
      "Windows",
      "待办",
      "待批准",
    ]]);
    assert.ok(b.tables.plan[0].命令提示词.startsWith(b.tables.templates[0].提示词) && b.tables.plan[0].命令提示词.includes("注意编码"));
    await assert.rejects(b.run("step", { todo: b.tables.plan[0]._id }), /还没有批准/);
    assert.ok(!github(b).includes("prepare"));
  } finally {
    await b.close();
  }
});

Deno.test("GitHub and development on one node take a requirement through two repositories to one Issue and two pull requests, once", async () => {
  const b = await bench();
  b.devices.github.node = b.devices.dev.node = "did:web:ood1.example";
  try {
    const item = requirement(b);
    b.tables.plan = [todo("t1", "a", "app", "feat/log"), todo("t2", "b", "sdk", "feat/log")];
    await b.run("start", { need: "need1" });
    assert.equal(item.阶段, "开发中");
    const base = b.tables.plan[0].基线;
    assert.match(base, /^[0-9a-f]{40}$/);
    await b.run("start", { need: "need1" });
    assert.equal(b.tables.plan[0].基线, base);

    await assert.rejects(step(b, "t2", {}, undefined, { os: "windows" }), /下一项是「t1」/);
    await assert.rejects(step(b, "t1", {}, undefined, { os: "macos" }), /要在 Linux 上执行/);
    let row = await step(b, "t1", {}, { status: "needs_input", summary: "", questions: ["用哪种格式？"] });
    assert.deepEqual([row.执行状态, row.待决问题, row.状态], ["等待指令", "用哪种格式？", "进行中"]);
    row = await step(b, "t1", { "app.txt": "坏了\n" });
    assert.deepEqual([row.执行状态, row.验证], ["验证未通过", "单仓验证未通过"]);
    const first = row.提交;
    row = await step(b, "t1", { "app.txt": "ok 日志\n", "version.txt": "2\n" }, undefined, { hint: "用 CSV", prompt: "临时提示词 {{任务}}" });
    assert.deepEqual([row.执行状态, row.设备, row.执行器, row.状态], ["待确认", "工作机", "Codex", "进行中"]);
    assert.notEqual(row.提交, first);
    assert.ok(row.命令提示词.startsWith("做「"));
    const asked = (await b.prompts()).at(-1)!;
    assert.ok(asked.prompt.startsWith("临时提示词 t1\n\n## 补充指示\n用 CSV"));
    assert.equal(b.tables.log.at(-1)!.提示词版本, stamp(b.tables.log.at(-1)!.提示词));
    row.状态 = "已完成";

    row = await step(b, "t2", { "app.txt": "ok sdk\n" }, undefined, { os: "linux", tool: "claude" });
    assert.deepEqual([row.执行状态, row.执行器, row.设备], ["待确认", "Claude Code", "工作机"]);
    await b.run("verify", { need: "need1" });
    assert.deepEqual([b.tables.verify[0].结论, b.tables.verify[0].最终组合, item.阶段], ["失败", false, "开发中"]);
    assert.match(b.tables.verify[0].报告, /integration\.sh 没有通过/);
    row = await step(b, "t2", { "version.txt": "2\n" }, undefined, { os: "linux", tool: "claude" });
    row.状态 = "已完成";
    await b.run("verify", { need: "need1" });
    assert.deepEqual([b.tables.verify[1].结论, b.tables.verify[1].最终组合, item.阶段], ["通过", true, "待验收"]);

    const list = acceptance(b);
    const delivery = {
      _id: "d1",
      交付标识: "dlv-1",
      需求: "need1",
      需求标题: "导出日志",
      验收: "通过",
      交付状态: "待创建",
      验收时间: new Date().toISOString(),
      主仓库: APP,
      "草稿 PR": false,
      交付清单: JSON.stringify(list),
      正文: "## 需求\n导出日志",
      验证记录: b.tables.verify[1].运行,
      版本摘要: b.tables.verify[1].版本摘要,
    };
    b.tables.deliveries = [{ ...delivery, _id: "d0", 验收: "退回" }, delivery];
    await assert.rejects(b.run("pr", { delivery: "d0" }), /没有通过/);
    assert.ok(!github(b).some((action) => writes.includes(action)));

    await b.github((s: Row) =>
      Object.assign(s, {
        lag: 3,
        faults: [
          { when: "after", match: "issue create -R " + APP, times: 1, text: "error connecting to api.github.com" },
          { when: "before", match: "pr create -R " + SDK, times: 1, text: "HTTP 403: Resource not accessible by personal access token" },
        ],
      })
    );
    await b.run("pr", { delivery: "d1" });
    assert.equal((await b.github()).repos[APP].issues.filter((one: Row) => !one.pull).length, 1);
    assert.deepEqual([b.tables.deliveries[1].交付状态, item.阶段], ["部分完成", "部分完成"]);
    assert.match(b.tables.deliveries[1].问题, /权限不足/);
    assert.deepEqual(b.tables.pulls.map((p) => [p.仓库, p.状态]), [["app", "已打开"], ["sdk", "失败"]]);
    await b.github((s: Row) => s.faults = [{ when: "after", match: "pr create -R " + SDK, times: 1, text: "error connecting to api.github.com" }]);
    await b.run("pr", { delivery: "d1" });
    assert.equal(b.tables.deliveries[1].交付状态, "已交付");
    await b.run("pr", { delivery: "d1" });
    assert.deepEqual([b.tables.deliveries[1].交付状态, b.tables.deliveries[1].问题, item.阶段], ["已交付", "", "已交付"]);
    const state = await b.github();
    const issues = state.repos[APP].issues.filter((i: Row) => !i.pull);
    assert.deepEqual([issues.length, state.repos[APP].pulls.length, state.repos[SDK].pulls.length], [1, 1, 1]);
    for (const url of b.tables.pulls.map((p) => p["PR 地址"])) assert.ok(issues[0].body.includes(url));
    for (const pull of [state.repos[APP].pulls[0], state.repos[SDK].pulls[0]]) assert.ok(pull.body.includes("Refs " + APP + "#" + issues[0].number));
    assert.equal(state.repos[SDK].pulls[0].sha, b.tables.plan[1].提交);

    b.docs["doc-need1"] += "- 新条件\n";
    await assert.rejects(b.run("pr", { delivery: "d1" }), /重新运行 DV/);
    await b.run("sync");
    assert.equal(b.tables.inbox.length, 0);
  } finally {
    await b.close();
  }
});

Deno.test("Two branches of one repository conflict in the lab, or become two draft pull requests", async () => {
  const b = await bench();
  try {
    const item = requirement(b);
    b.tables.plan = [todo("t1", "a", "app", "feat/a"), todo("t2", "b", "app", "feat/b")];
    await b.run("start", { need: "need1" });
    (await step(b, "t1", { "app.txt": "ok a\n" })).状态 = "已完成";
    (await step(b, "t2", { "app.txt": "ok b\n" })).状态 = "已完成";
    b.tables.repos[1].样例 = true;
    await b.run("verify", { need: "need1" });
    assert.equal(b.tables.verify[0].结论, "冲突");
    assert.match(b.tables.verify[0].报告, /app\.txt/);
    assert.equal(item.阶段, "开发中");
    b.tables.plan[1].状态 = "进行中";
    await assert.rejects(step(b, "t2", {}), /任务目录已被占用/);
    b.tables.repos[1].样例 = false;
    const undo = await step(b, "t2", { "app.txt": "ok\n", "b.txt": "b\n" });
    b.tables.repos[1].样例 = true;
    undo.状态 = "已完成";
    await b.run("verify", { need: "need1" });
    assert.deepEqual([b.tables.verify[1].结论, b.tables.verify[1].最终组合], ["失败", true]);
    assert.match(b.tables.verify[1].报告, /integration\.sh 没有通过/);
    b.tables.verify.push({ ...b.tables.verify[1], _id: "v", 结论: "通过", 运行: "v", 时间: new Date().toISOString() });
    const list = acceptance(b);
    b.tables.deliveries = [{
      _id: "d1",
      交付标识: "dlv-2",
      需求: "need1",
      需求标题: "同仓两分支",
      验收: "通过",
      验收时间: new Date().toISOString(),
      主仓库: APP,
      "草稿 PR": true,
      交付清单: JSON.stringify(list),
      正文: "正文",
      验证记录: "v",
      版本摘要: b.tables.verify[1].版本摘要,
    }];
    await b.run("pr", { delivery: "d1" });
    assert.deepEqual(b.tables.pulls.map((p) => [p.仓库, p.分支, p.状态]), [["app", "feat/a", "草稿"], ["app", "feat/b", "草稿"]]);
    assert.equal(b.tables.deliveries[0].交付状态, "已交付");

    const made = async () => {
      const state = await b.github();
      return state.repos[APP].issues.length + state.repos[APP].pulls.length;
    };
    const before = await made();
    for (const [kind, said] of [["issues", /2 个带同一交付标识的主 Issue，请人工核对/], ["pulls", /多个带同一标识的 PR，请人工核对/]] as const) {
      await b.github((s: Row) => {
        const all = s.repos[APP][kind];
        all.push({ ...all.find((one: Row) => !one.pull), number: 900 });
      });
      await b.run("pr", { delivery: "d1" });
      assert.match(b.tables.deliveries[0].问题, said);
      assert.notEqual(b.tables.deliveries[0].交付状态, "已交付");
      assert.equal(await made(), before + 1);
      await b.github((s: Row) => s.repos[APP][kind].pop());
    }
    await b.run("pr", { delivery: "d1" });
    assert.equal(b.tables.deliveries[0].交付状态, "已交付");
  } finally {
    await b.close();
  }
});

Deno.test("Another device needs an explicit Git handoff to continue from a verified commit, never over unsent changes", async () => {
  const b = await bench();
  try {
    requirement(b);
    b.tables.plan = [todo("t1", "a", "app", "feat/a")];
    await b.run("start", { need: "need1" });
    let row = await step(b, "t1", { "draft.txt": "半成品\n" }, { status: "needs_input", questions: ["继续？"] });
    assert.equal(row.未提交, "1 个文件");
    b.devices.dev = { name: "备用机", os: "linux" };
    await assert.rejects(step(b, "t1", { "app.txt": "ok 2\n" }), /没提交的改动/);
    b.devices.dev = { name: "工作机", os: "linux" };
    row = await step(b, "t1", { "app.txt": "ok 2\n" });
    assert.deepEqual([row.执行状态, row.未提交], ["待确认", ""]);
    b.devices.dev = { name: "备用机", os: "linux" };
    const digest = (value: string) => createHash("sha256").update(value).digest("hex");
    const repo = (device: string) => b.dir + "/" + device + "/workspaces/" + digest("bench") + "/git/" + digest(APP) + ".git";
    const handoff = async (from: string, to: string, head: string) => {
      const ref = "refs/aiws/pins/" + head;
      await sh(repo(to), "git", "fetch", repo(from), ref + ":" + ref);
    };
    await assert.rejects(step(b, "t1", { "app.txt": "ok 3\n" }), /缺少指定的提交/);
    assert.ok(!b.calls.some((c) => c.action === "copy" || c.action === "bundle"));
    await handoff("工作机", "备用机", row.提交);
    row = await step(b, "t1", { "app.txt": "ok 3\n" });
    assert.equal(row.设备, "备用机");
    b.devices.dev = { name: "工作机", os: "linux" };
    const last = row.提交;
    await handoff("备用机", "工作机", last);
    row = await step(b, "t1", {});
    assert.deepEqual([row.提交, row.执行状态], [last, "待确认"]);
    await b.agent({ exit: 1, files: { "x.txt": "x" }, answer: { status: "failed" } });
    await b.run("step", { todo: "t1" });
    row = b.find("plan", { _id: "t1" });
    assert.deepEqual([row.执行状态, row.未提交, row.提交], ["失败", "1 个文件", last]);
  } finally {
    await b.close();
  }
});

Deno.test("Pull requests from GitHub get one card each and a new round per commit", async () => {
  const b = await bench();
  try {
    const seed = b.dir + "/seed/" + SDK;
    await b.repo("acme/other", "main", { "a.txt": "a" });
    const push = async (text: string) => {
      await Deno.writeTextFile(seed + "/app.txt", text);
      await sh(seed, "git", "-c", "user.name=S", "-c", "user.email=s@x", "commit", "--quiet", "-am", "change");
      await sh(seed, "git", "push", "--quiet", b.dir + "/github/origin/" + SDK + ".git", "HEAD:refs/heads/fix/x");
    };
    await sh(seed, "git", "checkout", "--quiet", "-b", "fix/x");
    await push("ok x\n");
    const pull = (number: number, draft: boolean) => ({
      number,
      title: "修复 " + number,
      state: "OPEN",
      draft,
      author: "dev",
      base: "dev",
      head: "fix/x",
      sha: "",
      updated: "2026-01-01T00:00:00Z",
      body: "说明",
      reviews: [],
    });
    await b.github((s: Row) => s.repos[SDK].pulls = [pull(5, false), pull(6, true)]);
    await b.run("scan-pr");
    await b.run("scan-pr");
    assert.deepEqual(b.tables.items.map((i) => [i.编号, i.阶段, i.检查]), [["sdk#5", "待 Review", "通过"]]);
    const card = b.tables.items[0];
    await b.agent({ answer: { verdict: "需要修改", scope: "一处", findings: [{ file: "app.txt", line: 1, severity: "中", text: "缺测试" }] } });
    await b.run("audit", { pull: card._id, prompt: "审查 {{PR}}" });
    assert.deepEqual([card.阶段, card.已审提交, b.tables.reviews[0].轮次, b.tables.reviews[0].结论], ["Review 中", card.提交, 1, "需要修改"]);
    assert.ok((await b.prompts()).at(-1)!.prompt.includes("+ok x"));
    await b.run("return", { review: b.tables.reviews[0]._id, body: "请补测试" });
    await b.run("return", { review: b.tables.reviews[0]._id, body: "请补测试" });
    assert.equal((await b.github()).repos[SDK].pulls[0].reviews.length, 1);
    assert.match(b.tables.reviews[0].已发送, /pullrequestreview/);

    await push("ok y\n");
    await b.run("scan-pr");
    assert.equal(card.阶段, "待 Review");
    assert.notEqual(card.提交, card.已审提交);
    await assert.rejects(b.run("return", { review: b.tables.reviews[0]._id, body: "旧意见" }), /过期/);
    await b.agent({ answer: { verdict: "可以合入", findings: [] } });
    await b.run("audit", { pull: card._id, prompt: "审查" });
    assert.deepEqual(b.tables.reviews.map((r) => [r.轮次, r.结论]), [[1, "需要修改"], [2, "可以合入"]]);
    await b.github((s: Row) => s.repos[SDK].pulls[0].state = "MERGED");
    await b.run("scan-pr");
    assert.deepEqual([card.阶段, card.关闭], ["已合并", true]);
    assert.ok(!b.calls.some((c) => /merge/.test(c.action) && c.alias === "github"));
  } finally {
    await b.close();
  }
});

Deno.test("A release is blocked until every platform has a verified candidate", async () => {
  const b = await bench();
  try {
    const release = (platform: string, build: number) => ({ _id: platform, 版本: "1.0.0", 平台: platform, 仓库: "app", "Actions 运行": build, 产物: platform });
    b.tables.releases = [release("Linux", 7), release("Windows", 8)];
    await b.run("pack");
    assert.match(b.tables.log.at(-1)!.报告, /缺少 macOS/);
    await b.run("test", { release: "Linux" });
    assert.match(b.tables.releases[0].问题, /读不到 Actions/);
    const made = async (name: string, build: number, test: string) => {
      const dir = b.dir + "/github/artifacts/" + build + "/" + name;
      await Deno.mkdir(dir, { recursive: true });
      await Deno.writeTextFile(dir + "/app.bin", "bin");
      await Deno.writeTextFile(dir + "/VERSION", "1.0.0\n");
      await Deno.writeTextFile(dir + "/release-test.sh", test);
      await Deno.writeTextFile(dir + "/SHA256SUMS", await sh(dir, "sha256sum", "app.bin", "VERSION", "release-test.sh") + "\n");
      await b.github((s: Row) =>
        s.repos[APP].runs[build] = {
          headSha: "a".repeat(40),
          headBranch: "main",
          status: "completed",
          conclusion: "success",
          workflowName: "Build",
          url: "https://github.com/x",
        }
      );
    };
    await made("Linux", 7, 'echo "$1"\n[ "$1" != depends ] || { echo "no database" >&2; exit 1; }\n');
    for (const copyReceipt of [{ state: "pending" }, { sha256: "0".repeat(64) }]) {
      await assert.rejects(b.run("test", { release: "Linux" }, { copyReceipt }), /复制尚未核实/);
      assert.equal(b.calls.at(-1)?.action, "copy");
      assert.ok(!b.calls.some((c) => c.alias === "box"));
    }
    await b.run("test", { release: "Linux" });
    assert.deepEqual(b.calls.slice(-3).map((c) => [c.alias, c.action]), [
      ["github", "candidate"], ["candidate", "copy"], ["box", "test"],
    ]);
    assert.deepEqual([b.tables.releases[0].依赖, b.tables.releases[0].安装, b.tables.releases[0].结论], ["失败", "", "阻断"]);
    assert.match(b.tables.releases[0].问题, /no database/);
    await made("Linux", 7, 'echo "$1"\n[ "$1" != upgrade ]\n');
    await b.run("test", { release: "Linux" });
    assert.deepEqual([b.tables.releases[0].安装, b.tables.releases[0].升级, b.tables.releases[0].结论], ["通过", "失败", "阻断"]);
    await made("Linux", 7, 'echo "$1"\n');
    await b.run("test", { release: "Linux" });
    assert.equal(b.tables.releases[0].结论, "通过");
    for (const [name, os, build] of [["Windows", "windows", 8], ["macOS", "macos", 9]] as const) {
      await made(name, build, "exit 0\n");
      if (name === "macOS") b.tables.releases.push(release("macOS", 9));
      b.devices.box = { name: name + " 测试机", os };
      await assert.rejects(b.run("test", { release: name, os: "linux" }), /请重新选择设备/);
      await b.run("test", { release: name, os });
    }
    await b.run("pack");
    assert.equal(b.tables.log.at(-1)!.结果, "齐备");
    await Deno.mkdir(b.root("box") + "/hooks", { recursive: true });
    await Deno.writeTextFile(b.root("box") + "/hooks/release.sh", "exit 0\n");
    await Deno.writeTextFile(b.root("box") + "/hooks/claim.sh", "echo busy >&2\nexit 1\n");
    await assert.rejects(b.run("test", { release: "macOS", os: "macos" }), /busy/);
  } finally {
    await b.close();
  }
});

function acceptance(b: Bench) {
  const plan = readPlan(configuration(b.tables.repos, b.tables.policy, true), b.tables.plan);
  const result = finalCheck(plan, b.tables.verify, b.docs["doc-need1"]);
  assert.ok(result.ok, result.why);
  return deliveryList(plan, result.bases);
}

Deno.test("All workbench macros ask only for controlled operations and separate external writes", () => {
  const keys = Object.keys(macros) as (keyof typeof macros)[];
  assert.equal(keys.length, 17);
  for (const key of keys) {
    const { program } = macroOps(key, "macros-content", "a").payload;
    const source = atob(assets.find((a) => a.placeholder === program.source)!.base64);
    assert.equal(program.api_version, 4);
    assert.ok(!program.manifest.targets);
    assert.equal(program.manifest.commands.length === 0, ["config", "pack"].includes(key));
    assert.doesNotMatch(source, /aiws\.(runtime|copy)\(|executor\.exec|\balias\.aiws-|\bargv\b|\bstdin\b/);
    for (const command of program.manifest.commands) {
      assert.equal(command.version, 1);
      const [module, operation] = command.id.split(".");
      assert.ok(["github", "external", "file"].includes(module));
      assert.ok(!["github.bundle", "github.accept", "github.push"].includes(command.id));
      if (command.id === "file.copy") assert.equal(key, "test");
      if (["publish", "proposal"].includes(command.resource)) assert.equal(key, "pr");
      if (module === "github" && writes.includes(operation)) {
        assert.equal(key, operation === "review" ? "return" : "pr");
        assert.equal(program.manifest.confirm, true);
      }
    }
  }
});

Deno.test("A moved target, a later failure or a stale verification run blocks every write", async () => {
  const b = await bench();
  try {
    requirement(b);
    b.tables.plan = [todo("t1", "a", "app", "feat/a"), todo("t2", "b", "sdk", "feat/b")];
    await b.run("start", { need: "need1" });
    (await step(b, "t1", { "a.txt": "a" })).状态 = "已完成";
    (await step(b, "t2", { "b.txt": "b" })).状态 = "已完成";
    await b.run("verify", { need: "need1" });
    const passed = b.tables.verify[0];
    assert.equal(passed.结论, "通过");
    const delivery = {
      _id: "d",
      交付标识: "d3",
      需求: "need1",
      需求标题: "联合验证",
      验收: "通过",
      主仓库: APP,
      正文: "正文",
      交付清单: JSON.stringify(acceptance(b)),
      验证记录: passed.运行,
      版本摘要: passed.版本摘要,
    };
    b.tables.deliveries = [delivery];
    const run = () => b.run("pr", { delivery: "d" });
    b.tables.verify.push({ ...passed, _id: "f", 运行: "f", 结论: "失败", 时间: new Date().toISOString() });
    await assert.rejects(run(), /最新一次最终组合/);
    b.tables.verify[1].结论 = "通过";
    await assert.rejects(run(), /最新一次联合验证/);
    b.tables.verify.pop();
    b.tables.repos[1].目标分支 = "de-v";
    await assert.rejects(run(), /重新运行 DV/);
    b.tables.repos[1].目标分支 = "dev";
    b.tables.repos[1]["GitHub URL"] = "https://github.com/acme/workbenchsdk";
    await assert.rejects(run(), /重新运行 DV/);
    b.tables.repos[1]["GitHub URL"] = "https://github.com/" + SDK;
    const seed = b.dir + "/seed/" + SDK;
    await sh(seed, "git", "-c", "user.name=S", "-c", "user.email=s@x", "commit", "--allow-empty", "-m", "base advanced");
    await sh(seed, "git", "push", b.dir + "/github/origin/" + SDK + ".git", "HEAD:refs/heads/dev");
    await assert.rejects(run(), /目标分支已变化/);
    assert.ok(!github(b).some((action) => writes.includes(action)));
    await b.run("verify", { need: "need1" });
    assert.equal(b.tables.verify[1].结论, "通过");
    assert.notEqual(passed.版本摘要, b.tables.verify[1].版本摘要);
    assert.ok(b.tables.verify[1].版本.includes(await sh(seed, "git", "rev-parse", "HEAD")));
    await assert.rejects(run(), /重新验收/);
    assert.ok(!github(b).some((action) => writes.includes(action)));
  } finally {
    await b.close();
  }
});

Deno.test("Device rejection launches no tools and replay returns the first receipt", async () => {
  const b = await bench();
  try {
    const job = { id: "github.status", version: 1, run_id: "r", operation_id: "o", trigger: "manual", args: { repo: APP, base: "main" } };
    for (
      const patch of [
        { id: "executor.exec" },
        { id: "obj.call" },
        { id: "agent.runtime" },
        { version: 2 },
        { workspace_id: "unknown" },
        { args: { ...job.args, repo: "acme/other" } },
        { args: { ...job.args, argv: ["git"] } },
        { args: { ...job.args, token: "x" } },
        { id: "github.prepare", trigger: "schedule", args: { ...job.args, branch: "feat/x" } },
      ]
    ) {
      const response = await b.job("github", { ...job, ...patch });
      assert.ok(!response.ok);
      assert.match(response.error.message, /授权|无效|拒绝/);
    }
    b.devices.dev.node = "did:web:ood1.example";
    const wrongRole = await b.job("dev", job);
    assert.equal(wrongRole.ok, false);
    const ghLog = b.dir + "/github/gh.log";
    await assert.rejects(Deno.stat(ghLog), Deno.errors.NotFound);
    const reply = await b.job("github", job);
    assert.ok(reply.ok, JSON.stringify(reply));
    const calls = await Deno.readTextFile(ghLog);
    assert.deepEqual(await b.job("github", job), reply);
    const changed = await b.job("github", { ...job, args: { repo: SDK, base: "dev" } });
    assert.match(changed.error.message, /操作编号/);
    assert.equal(await Deno.readTextFile(ghLog), calls);
  } finally {
    await b.close();
  }
});

Deno.test("Failed jobs release both environments and the next claim recovers an interrupted lease", async () => {
  const b = await bench();
  const artifact = { id: "a".repeat(64), sha256: "a".repeat(64) };
  try {
    for (const alias of ["dv", "box"]) {
      const dir = b.root(alias);
      await Deno.mkdir(dir + "/hooks", { recursive: true });
      await Deno.writeTextFile(dir + "/hooks/claim.sh", "mkdir .claimed || exit 3\necho claim >> trace\n");
      await Deno.writeTextFile(dir + "/hooks/release.sh", "rmdir .claimed || exit 3\necho release >> trace\n");
      await Deno.mkdir(dir + "/.claimed");
      await Deno.writeTextFile(dir + "/.leased", crypto.randomUUID());
      const args = alias === "dv"
        ? {
          primary: "app",
          repos: [{ name: "app", repo: APP, base: "main", sha: "b".repeat(40), branches: [{ branch: "feat/test", head: "c".repeat(40) }], artifact }],
        }
        : { os: "linux", artifact };
      for (const operation_id of ["1", "2"]) {
        const reply = await b.job(alias, {
          id: alias === "dv" ? "coding.verify" : "coding.test",
          version: 1,
          run_id: "r",
          operation_id,
          trigger: "manual",
          args,
        });
        assert.equal(reply.ok, false);
        await assert.rejects(Deno.stat(dir + "/.claimed"), Deno.errors.NotFound);
      }
      assert.equal(await Deno.readTextFile(dir + "/trace"), "release\nclaim\nrelease\nclaim\nrelease\n");
    }
  } finally {
    await b.close();
  }
});

Deno.test({
  name: "Interrupting a claim releases only this lease and cannot replay the original job",
  ignore: Deno.build.os === "windows",
  async fn() {
    const b = await bench();
    const artifact = { id: "a".repeat(64), sha256: "a".repeat(64) };
    try {
      for (const alias of ["dv", "box"]) {
        const dir = b.root(alias);
        const hooks = new URL("../../../../../test/aiws_vibe_coding/hooks/", import.meta.url);
        await Deno.mkdir(dir + "/hooks", { recursive: true });
        await Deno.copyFile(new URL("release.sh", hooks), dir + "/hooks/release.sh");
        const claim = await Deno.readTextFile(new URL("claim.sh", hooks));
        const args = alias === "dv"
          ? {
            primary: "app",
            repos: [{ name: "app", repo: APP, base: "main", sha: "b".repeat(40), branches: [{ branch: "feat/test", head: "c".repeat(40) }], artifact }],
          }
          : { os: "linux", artifact };
        const request = { id: alias === "dv" ? "coding.verify" : "coding.test", version: 1, run_id: "r", trigger: "manual", args };
        const held = dir + "/.claimed";
        for (const signal of ["SIGTERM", "SIGKILL"] as const) {
          await Deno.writeTextFile(dir + "/hooks/claim.sh", claim + "exec sleep 1\n");
          const job = { ...request, operation_id: signal };
          const interrupted = b.job(alias, job, async (child) => {
            for (let n = 0; n < 300; n++) {
              if (await Deno.stat(held).catch(() => null)) {
                child.kill(signal);
                return;
              }
              await new Promise((resolve) => setTimeout(resolve, 10));
            }
            throw Error("claim was not reached");
          });
          if (signal === "SIGKILL") {
            await assert.rejects(interrupted);
            assert.equal(await Deno.readTextFile(dir + "/.leased"), (await Deno.readTextFile(held)).trim());
          } else {
            assert.equal((await interrupted).ok, false);
            await assert.rejects(Deno.stat(held), Deno.errors.NotFound);
          }
          assert.equal((await b.job(alias, job)).error.code, "OUTCOME_UNKNOWN");
          await Deno.writeTextFile(dir + "/hooks/claim.sh", claim);
          assert.equal((await b.job(alias, { ...request, operation_id: signal + "-next" })).ok, false);
          await assert.rejects(Deno.stat(held), Deno.errors.NotFound);
          await assert.rejects(Deno.stat(dir + "/.leased"), Deno.errors.NotFound);
        }
        await Deno.writeTextFile(held, "other owner");
        assert.equal((await b.job(alias, { ...request, operation_id: "busy" })).ok, false);
        assert.equal(await Deno.readTextFile(held), "other owner");
      }
    } finally {
      await b.close();
    }
  },
});

Deno.test("A named task uses one trusted script, real sibling Git worktrees and the approved branch", async () => {
  const b = await bench();
  try {
    requirement(b);
    const hooks = b.dir + "/.buckyos-aiws/hooks/worktrees";
    await Deno.mkdir(hooks, { recursive: true, mode: 0o700 });
    const hook = hooks + "/buckyos.sh";
    const script = await Deno.readTextFile(new URL("../../../../../test/aiws_vibe_coding/hooks/worktrees/buckyos.sh", import.meta.url));
    b.tables.policy[0].工作树脚本 = "buckyos";
    const plan = { need: "need1", task: "plan-wslc", prompt: "拆分" };
    await assert.rejects(b.run("develop", { ...plan, task: "../bad" }), /任务英文名/);
    await assert.rejects(b.run("develop", plan), /没有安装工作树脚本/);
    await Deno.writeTextFile(hook, "exit 2\n", { mode: 0o600 });
    await assert.rejects(b.run("develop", plan), /工作树脚本执行失败/);
    assert.equal((await b.prompts()).length, 0);
    await Deno.writeTextFile(hook, 'printf "%s %s\\n" "$#" "$1" >> "$HOME/tasks"\n' + script);
    const answer = { plan: [{ title: "导出日志", task: "fix-wslc", repo: "app", branch: "fix/wslc", os: "linux" }] };
    await b.agent({ answer });
    await b.run("develop", plan);
    const first = (await b.prompts())[0];
    assert.ok(first.cwd.endsWith("/tasks/plan-wslc/app"));
    assert.ok(first.args.includes("read-only"));
    assert.ok((await Deno.stat(first.cwd + "/.git")).isFile);
    assert.equal(await Deno.readTextFile(first.cwd + "/../sdk/version.txt"), "1\n");
    assert.equal(await sh(first.cwd, "git", "rev-parse", "--abbrev-ref", "HEAD"), "HEAD");
    const [row] = b.tables.plan;
    assert.equal(row.任务英文名, "fix-wslc");
    await b.run("start", { need: "need1" });
    await step(b, row._id, { "pending.txt": "local" }, { status: "needs_input" });
    const edit = (await b.prompts())[1];
    assert.ok(edit.cwd.endsWith("/tasks/fix-wslc/app"));
    assert.ok(edit.args.includes("workspace-write"));
    assert.equal(await sh(edit.cwd, "git", "branch", "--show-current"), "fix/wslc");
    assert.equal(await sh(edit.cwd, "git", "rev-parse", "HEAD"), row.基线);
    const prev = configuration(b.tables.repos, b.tables.policy, true);
    const legacy = legacyTask(row._id, {
      repo: row.仓库, branch: row.分支, task_name: row.任务英文名, device: row.设备, base: row.基线,
    }, prev.repos.map(({ alias, path, base }: Row) => ({ alias, path, base })), "buckyos");
    row.项目基线 = JSON.stringify(legacy);
    row.仓库清单 = JSON.stringify(legacy.repos);
    b.tables.policy[0].工作树脚本 = "new-script";
    b.tables.policy[0].产品主仓 = "sdk";
    b.tables.repos[0].目标分支 = "new-base";
    const changed = configuration(b.tables.repos, b.tables.policy, true);
    assert.throws(() => readPlan(changed, [{ ...row, 仓库清单: "" }]), /缺少逐仓/);
    assert.throws(() => readPlan(changed, [{ ...row, 分支: "other" }]), /不符/);
    assert.equal(readPlan(changed, [row])[0].repo.base, "main");
    await step(b, row._id, { "app.txt": "ok next\n" });
    assert.equal(JSON.parse(row.仓库清单)[0].head, row.提交);
    assert.equal(row.任务目录, edit.cwd);
    assert.equal(await Deno.readTextFile(edit.cwd + "/pending.txt"), "local");
    assert.equal(await Deno.readTextFile(b.dir + "/tasks"), "1 plan-wslc\n1 fix-wslc\n");
    assert.equal(await Deno.readTextFile(first.cwd + "/app.txt"), "ok\n");
    assert.equal((await b.prompts())[2].cwd, edit.cwd);
    assert.equal(row.执行状态, "待确认");
  } finally {
    await b.close();
  }
});
