/* The background macros as they are packed, with the program host of the service and a stand-in for the commands: what
 * they ask of a device, what they write, and what they refuse. */

import { deepEqual, equal, match, rejects } from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { ProgramHost } from "../../../../../frame/aiworkspace/aiws/aiws.js";
import { assets, backOp, fronts } from "./macros.mjs";
import { tables } from "./schema.mjs";

// deno-lint-ignore no-explicit-any
type Row = Record<string, any>;
type Call = { id: string; resource: string; args: Row };

const task = { _id: "t1", 标识: "0.8.0/登录", 名称: "登录", 类型: "开发", 状态: "未开始", 目标: "登录失败时重试", 英文名: "login", 版本: "0.8.0" };
const ready = { ...task, Runtime: "linux", 目录: "/work/0.8.0/login", 分支: "feature/0.8.0/login", 仓库清单: [{ name: "app", dir: "app" }] };
const prompts = [{ _id: "p1", 操作: "生成计划", 提示词: "计划 {{任务}}\n{{现有计划}}" }, { _id: "p2", 操作: "执行", 提示词: "做 {{TODO}}，{{附加意图}}，{{分支}}" }, { _id: "p3", 操作: "测试", 提示词: "测 {{目标}}" }];

async function run(key: string, given: Record<string, Row[]>, params: Row, answer: (call: Call) => Row) {
  const { payload } = backOp(key, "a");
  const { manifest } = payload.program;
  const root = mkdtempSync(join(tmpdir(), "console-"));
  try {
    const put = (path: string, text: string) => {
      mkdirSync(dirname(join(root, path)), { recursive: true });
      writeFileSync(join(root, path), text);
    };
    for (const [name, input] of Object.entries(manifest.inputs) as [string, Row][]) {
      put(`context/entities/${input.entity_id}/schema.json`, JSON.stringify({ fields: input.fields }));
      put(`context/entities/${input.entity_id}/rows.jsonl`, (given[name] ?? []).map((row) => JSON.stringify({
        id: row._id, v: Object.fromEntries(input.fields.filter((f: Row) => row[f.name] != null).map((f: Row) => [f.field_id, row[f.name]])),
      })).join("\n"));
    }
    put("context/inputs.json", JSON.stringify(Object.fromEntries((Object.entries(manifest.inputs) as [string, Row][]).map(([name, i]) => [name, { entity_id: i.entity_id, type_id: i.type_id }]))));
    put("request.json", JSON.stringify({ run_id: "run1", now: "2026-01-02T03:04:05Z", today: "2026-01-02", params, trigger: { principal: "tester" }, release: { version: 1 } }));
    const host = new ProgramHost(root);
    const calls: Call[] = [];
    // deno-lint-ignore no-explicit-any
    (globalThis as any).__aiwsBridge = async (_op: string, call: Call) => {
      if (!manifest.commands.some((one: Row) => one.id === call.id && one.resource === call.resource)) throw Error("undeclared command");
      calls.push(call);
      return await { result: answer(call) };
    };
    const source = assets.find((one) => one.placeholder === payload.program.source)!;
    await (await import("data:text/javascript;base64," + source.base64)).default(host.aiws);
    const results: Record<string, Row[]> = {};
    for (const result of host.results as Row[]) {
      const declared = manifest.results[result.name] ?? (() => { throw Error("undeclared result " + result.name); })();
      if (declared.type !== "table_rows") continue;
      for (const field of result.fields) if (!declared.fields.some((f: Row) => f.name === field)) throw Error(result.name + " writes undeclared " + field);
      results[result.name] = result.rows;
    }
    deepEqual(host.results.map((one: Row) => one.name).sort(), Object.keys(manifest.results).sort());
    return { calls, results };
  } finally {
    rmSync(root, { recursive: true });
  }
}
const exited = (stdout: Row, more: Row = {}) => ({ state: "exited", exit_code: 0, stdout: JSON.stringify(stdout), stderr: "", stdout_truncated: false, stderr_truncated: false, op_id: "op1", ...more });
const request = (call: Call) => call.args.request;

Deno.test("setup: the repositories, the branch and the listed files go to the chosen device; what it made is written once", async () => {
  const repos = [
    { _id: "r1", 名称: "app", 目标分支: "main", 主仓: true, 布局: "同级目录" }, { _id: "r2", 名称: "sdk", 目标分支: "dev", 布局: "同级目录" },
    { _id: "r3", 名称: "lib", 布局: "子模块", 目录: "third/lib" }, { _id: "r4", 名称: "site", 布局: "不参与开发" },
  ];
  const made = { dir: "/work/0.8.0/login", branch: "feature/0.8.0/login", repos: [{ name: "app", dir: "app", head: "a".repeat(40), reused: false }], files: [{ name: "app.env", repo: "app", path: ".env", state: "missing" }], missing: ["app.env"], guide: [{ path: "app/AGENTS.md", text: "先跑测试" }] };
  const { calls, results } = await run("setup", { tasks: [task], repos, files: [{ _id: "f1", 清单名: "app.env", 仓库: "app", 放到: ".env", 必需: true }] }, { task: "t1", runtime: "windows" }, () => exited(made));
  equal(calls[0].resource, "windows");
  deepEqual(request(calls[0]), { action: "setup", run_id: "run1", args: {
    dir: "0.8.0/login", branch: "feature/0.8.0/login", files: [{ name: "app.env", repo: "app", path: ".env", required: true }],
    repos: [{ name: "app", role: "main", base: "main" }, { name: "sdk", role: "sibling", base: "dev" }, { name: "lib", role: "submodule", path: "third/lib" }],
  } });
  equal(results.tasks[0].环境, "缺少私有文件：app.env");
  match(results.tasks[0]["Agent 说明"], /先跑测试/);
  deepEqual([results.ops[0].运行, results.ops[0].操作, results.ops[0].版本], ["run1", "准备环境", "0.8.0"]);
  await rejects(run("setup", { tasks: [task], repos: repos.slice(1) }, { task: "t1", runtime: "linux" }, () => exited(made)), /主仓/);
  await rejects(run("setup", { tasks: [task], repos }, { task: "t1", runtime: "linux" }, () => exited({}, { exit_code: 3, stderr: "目录里已有别的内容" })), /退出码 3.*目录里已有别的内容.*op1/s);
  await rejects(run("setup", { tasks: [task], repos }, { task: "t1", runtime: "linux" }, () => exited(made, { stdout_truncated: true })), /被截断/);
});

Deno.test("plan: lines are kept by their number, finished ones stay as they are, what should go is only proposed", async () => {
  const todos = [
    { _id: "d1", 标识: "k1", 任务: task.标识, 任务项: "补重试", 状态: "待办" }, { _id: "d2", 标识: "k2", 任务: task.标识, 任务项: "写测试", 状态: "已完成" },
    { _id: "d3", 标识: "k3", 任务: "0.9.0/登录", 任务项: "另一个版本的", 状态: "待办" },
  ];
  const said = "好的\n```json\n" + JSON.stringify({ summary: "两步", todos: [{ id: "k1", title: "补重试（一次）", detail: "改 app" }, { id: "k2", title: "改写已完成的" }, { title: "更新文档" }], drop: ["k1", "k3"] }) + "\n```";
  const { calls, results } = await run("plan", { tasks: [ready], prompts, todos }, { task: "t1", hint: "小步", agent: "codex", runtime: "linux" }, () => exited({ report: said, repos: [], changed: false }));
  const { args } = request(calls[0]);
  equal(args.mode, "report");
  match(args.prompt, /k1[\s\S]*k2/);
  equal(args.prompt.includes("另一个版本的"), false);
  deepEqual(results.todos.map((todo) => [todo._id, todo.任务项]), [["d1", "补重试（一次）"], [undefined, "更新文档"]]);
  match(results.ops[0].报告, /建议去掉，由你决定：\n- 补重试$/);
  await rejects(run("plan", { tasks: [ready], prompts, todos }, { task: "t1", runtime: "linux" }, () => exited({ report: "我没有计划", repos: [] })), /没有得到计划/);
  await rejects(run("plan", { tasks: [task], prompts, todos }, { task: "t1", runtime: "linux" }, () => exited({})), /先准备开发环境/);
});

Deno.test("run: one line on the task's own device; a report leaves the code alone; nothing is finished without the person", async () => {
  const todos = [{ _id: "d1", 标识: "k1", 任务: task.标识, 任务项: "补重试", 说明: "只试一次", 状态: "待办" }, { _id: "d3", 标识: "k3", 任务: "0.9.0/登录", 任务项: "别的", 状态: "待办" }];
  const given = { tasks: [ready], prompts, todos };
  const params = { task: "t1", todo: "d1", mode: "修改代码", hint: "只改 app", agent: "claude", runtime: "linux" };
  const state = { report: "改好了", changed: true, repos: [{ name: "app", head: "b".repeat(40), commits: 1, dirty: false }] };
  const { calls, results } = await run("run", given, params, () => exited(state));
  deepEqual(request(calls[0]).args, { dir: "0.8.0/login", agent: "claude", mode: "change", prompt: "做 补重试\n只试一次，只改 app，feature/0.8.0/login", repos: ready.仓库清单 });
  deepEqual([results.todos[0]._id, results.todos[0].状态, results.tasks[0].状态], ["d1", "进行中", "待确认"]);
  match(results.ops[0].报告, /改好了\n- app　bbbbbbbbbbbb　新增 1 个提交/);
  const report = await run("run", { ...given, tasks: [{ ...ready, 类型: "测试" }] }, { ...params, todo: undefined, mode: "只产出报告" }, () => exited({ ...state, changed: false, report: "通过" }));
  deepEqual(report.results.todos, []);
  equal(request(report.calls[0]).args.prompt, "测 登录失败时重试");
  await rejects(run("run", given, { ...params, mode: "只产出报告" }, () => exited(state)), /代码有变化/);
  await rejects(run("run", given, { ...params, todo: "d3" }, () => exited(state)), /不属于这个任务/);
  await rejects(run("run", given, { ...params, runtime: "windows" }, () => exited(state)), /目录在「linux」上/);
});

Deno.test("GitHub: only the marked repositories, a page at a time; a pull request goes to the version of its branch", async () => {
  const repos = [{ _id: "r1", 名称: "app", 地址: "https://github.com/acme/app", "同步 Issue": true, "同步 PR": true }, { _id: "r2", 名称: "sdk", 地址: "https://github.com/acme/sdk" }];
  const issue = (number: number) => ({ number, title: "I" + number, html_url: "u" + number, state: "open", body: "", updated_at: "2026-01-01T00:00:0" + number + "Z" });
  const got = await run("issues", { repos, issues: [{ _id: "i1", 标识: "R#1", 标题: "I1", 状态: "open", 正文: "" }] }, {}, ({ args }) => args.offset ? { id: "R", items: [{ ...issue(3), pull: true }, issue(4)], truncated: false } : { id: "R", items: [issue(1), issue(2)], truncated: true });
  deepEqual(got.calls.map((call) => [call.args.repo, call.args.offset]), [["acme/app", 0], ["acme/app", 2]]);
  deepEqual(got.results.issues.map((row) => row.标识), ["R#2", "R#4"]);
  deepEqual([got.results.repos[0].同步结果, got.results.repos[0].已同步到], ["新增 2，更新 0", "2026-01-01T00:00:04Z"]);
  const later = await run("issues", { repos, issues: [{ _id: "i1", 标识: "R#1", 标题: "I1", 状态: "open", 正文: "" }] }, {}, () => ({ id: "R", items: [{ ...issue(1), state: "closed" }, { ...issue(2), state: "closed" }], truncated: false }));
  deepEqual(later.results.issues.map((row) => [row.标识, row.状态]), [["R#1", "closed"]]);
  const pull = (number: number, headRefName: string, state = "OPEN") => ({ number, state, title: "P" + number, headRefName, baseRefName: "main", headRefOid: "c", url: "p", isDraft: false, updatedAt: "" });
  const pulls = await run("pulls", {
    repos, tasks: [{ _id: "t1", 分支: ready.分支, 版本: "0.8.0" }], versions: [{ _id: "v1", 标识: "0.9.0", 默认: true }], pulls: [{ _id: "x", 标识: "R#1", 标题: "P1", 状态: "待 Review", 仓库: "app", 编号: 1, 提交: "c", 版本: "0.7.0" }],
  }, {}, ({ id }) => id === "github.pulls" ? { id: "R", items: [pull(2, ready.分支), pull(3, "other")] } : { pull: pull(1, "old", "MERGED") });
  deepEqual(pulls.results.pulls.map((row) => [row.编号, row.状态, row.版本]), [[2, "待 Review", "0.8.0"], [3, "待 Review", "0.9.0"], [1, "已合并", "0.7.0"]]);
});

Deno.test("front: what each macro writes is a field of its table", async () => {
  const known = new Set(Object.values(tables).flatMap((table) => (table as { fields: { name: string }[] }).fields.map((f) => f.name)));
  for (const key of Object.keys(fronts)) {
    const source = await Deno.readTextFile(new URL(`./front/${key}.js`, import.meta.url));
    for (const [, body] of source.matchAll(/fields: \{ ([^{}]*) \}/g)) {
      for (const [, name] of body.matchAll(/(?:^|, )['"]?([一-鿿][^:'"]*)['"]?:/g)) equal(known.has(name.trim()), true, key + " " + name);
    }
  }
});
