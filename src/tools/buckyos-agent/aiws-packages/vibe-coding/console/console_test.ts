/* The background macros as they are packed, with the program host of the service and a stand-in for the commands: what
 * they ask of a machine, what they write, and what they refuse. */

import { deepEqual, equal, match, rejects } from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { ProgramHost } from "../../../../../frame/aiworkspace/aiws/aiws.js";
import { assets, backOp, commands, fronts } from "./macros.mjs";
import { tables } from "./schema.mjs";

// deno-lint-ignore no-explicit-any
type Row = Record<string, any>;
type Call = { name: string; argv: string[]; runtime?: string };

const task = { _id: "t1", 标识: "0.8.0/登录", 名称: "登录", 类型: "开发", 状态: "未开始", 目标: "登录失败时重试", 英文名: "login", 版本: "0.8.0" };
const ready = { ...task, 所在设备: "devbox", 机器编号: "m1", 目录: "/work/0.8.0/login", 分支: "feature/0.8.0/login", 当前提交: "a".repeat(40), 仓库清单: [{ name: "app", role: "main", dir: "app", branch: "feature/0.8.0/login" }] };
const listed = [{ _id: "f1", 清单名: "app.env", 仓库: "app", 放到: ".env", 必需: true }];
const prompts = [{ _id: "p1", 操作: "生成计划", 提示词: "计划 {{任务}}\n{{现有计划}}" }, { _id: "p2", 操作: "执行", 提示词: "做 {{TODO}}，{{附加意图}}，{{分支}}" }, { _id: "p3", 操作: "测试", 提示词: "测 {{目标}}" }, { _id: "p4", 操作: "审查", 提示词: "审 {{对象}}" }];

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
    put("request.json", JSON.stringify({ run_id: "run1", workspace_id: "w1", now: "2026-01-02T03:04:05Z", today: "2026-01-02", params, trigger: { principal: "tester" }, release: { version: 1 } }));
    const host = new ProgramHost(root);
    const calls: Call[] = [];
    // deno-lint-ignore no-explicit-any
    (globalThis as any).__aiwsBridge = async (op: string, call: Call) => {
      if (op !== "exec" || !commands.some(({ name }) => name === call.name)) throw Error(call.name + " is not a command of the template");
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
const exited = (stdout: Row, more: Row = {}) => ({ state: "exited", exit_code: 0, stdout: JSON.stringify({ tool: 5, host: "devbox", system: "Linux 7", ...stdout }), stderr: "", stdout_truncated: false, stderr_truncated: false, ...more });
const request = (call: Call) => JSON.parse(call.argv[0]);

Deno.test("setup: the repositories, the branch and the listed files go to the chosen machine; what it made is written once", async () => {
  const repos = [
    { _id: "r1", 名称: "app", 目标分支: "main", 主仓: true, 布局: "同级目录" }, { _id: "r2", 名称: "sdk", 目标分支: "dev", 布局: "同级目录" },
    { _id: "r3", 名称: "lib", 布局: "子模块", 目录: "third/lib" }, { _id: "r4", 名称: "site", 布局: "不参与开发" },
  ];
  const made = { dir: "/work/0.8.0/login", branch: "feature/0.8.0/login", prepared: [], repos: [{ name: "app", dir: "app", head: "a".repeat(40), reused: false, base: "main" }], files: [{ name: "app.env", repo: "app", path: ".env", state: "missing" }], missing: ["app.env"], guide: [{ path: "app/AGENTS.md", text: "先跑测试" }] };
  const { calls, results } = await run("setup", { tasks: [{ ...task, 平台: "Windows" }], repos, files: listed }, { task: "t1", runtime: "m2" }, () => exited(made));
  deepEqual([calls[0].name, calls[0].runtime, calls[0].argv.length], ["workspace", "m2", 1]);
  deepEqual(request(calls[0]), { action: "setup", run_id: "run1", args: {
    owner: "w1/0.8.0/登录", os: "windows", dir: "0.8.0/login", branch: "feature/0.8.0/login", adopt: false, files: [{ name: "app.env", repo: "app", path: ".env", required: true }],
    repos: [{ name: "app", role: "main", base: "main" }, { name: "sdk", role: "sibling", base: "dev" }, { name: "lib", role: "submodule", path: "third/lib" }],
  } });
  deepEqual([results.tasks[0].环境, results.tasks[0].所在设备, results.tasks[0].机器编号], ["缺少私有文件：app.env", "devbox", "m2"]);
  match(results.tasks[0]["Agent 说明"], /先跑测试/);
  deepEqual([results.ops[0].运行, results.ops[0].操作, results.ops[0].版本], ["run1", "准备环境", "0.8.0"]);
  const steps = [{ repo: "app", command: "pnpm install", ok: true }, { repo: "app", command: "pnpm build", ok: false, output: "退出码 1：没有网络" }];
  const broken = (await run("setup", { tasks: [task], repos }, { task: "t1", runtime: "m2" }, () => exited({ ...made, missing: [], prepared: steps }))).results;
  equal(broken.tasks[0].环境, "要重新准备，app 的 pnpm build 没有成功");
  match(broken.ops[0].报告, /app　pnpm install　已完成\n- app　pnpm build　没有成功\n退出码 1：没有网络/);
  await rejects(run("setup", { tasks: [task], repos: repos.slice(1) }, { task: "t1", runtime: "m1" }, () => exited(made)), /主仓/);
  await rejects(run("setup", { tasks: [task], repos }, { task: "t1", runtime: "m1" }, () => exited({}, { exit_code: 3, stderr: "目录里已有别的内容" })), /退出码 3.*目录里已有别的内容/s);
  await rejects(run("setup", { tasks: [task], repos }, { task: "t1", runtime: "m1" }, () => exited(made, { stdout_truncated: true })), /没有读完整/);
  await rejects(run("setup", { tasks: [task], repos }, { task: "t1", runtime: "m1" }, () => exited({ ...made, tool: 4 })), /aiws-workspace 太旧/);
  await rejects(run("setup", { tasks: [task], repos }, { task: "t1", runtime: "m1" }, () => ({ state: "start_failed", error: { detail: "aiws-workspace did not start on Dev: No such file" } })), /No such file.*点「准备机器」/s);
  await rejects(run("setup", { tasks: [task], repos }, { task: "t1", runtime: "m1" }, () => ({ simulated: true })), /试运行/);
});

Deno.test("setup: a version's own branch, a pull request, a commit and a package say what the directory is about", async () => {
  const repos = [{ _id: "r1", 名称: "app", 目标分支: "main", 主仓: true, 布局: "同级目录" }, { _id: "r2", 名称: "sdk", 目标分支: "dev", 布局: "同级目录" }];
  const head = "c".repeat(40);
  const made = (more: Row = {}) => ({ dir: "/work/0.8.0/login", branch: null, prepared: [], repos: [{ name: "app", dir: "app", head: "a".repeat(40), base: "main" }, { name: "sdk", dir: "sdk", head, base: "dev" }], files: [], missing: [], guide: [], ...more });
  const versions = [{ _id: "v1", 标识: "0.8.0", 目标分支: "release/0.8" }];
  const review = { ...task, 类型: "Review", 对象仓库: "sdk", PR: 7, 提交: head };
  const { calls, results } = await run("setup", { tasks: [review], repos, versions }, { task: "t1", runtime: "m1" }, () => exited(made()));
  const { args } = request(calls[0]);
  deepEqual([args.branch, args.subject, args.repos.map((repo: Row) => repo.base)], [null, { repo: "sdk", commit: head, pull: 7 }, ["release/0.8", "dev"]]);
  deepEqual([results.tasks[0].分支, results.tasks[0].当前提交, results.ops[0].设备], ["", head, "devbox"]);
  match(results.ops[0].报告, /仓库 sdk 的 PR #7，提交 c{40}/);
  const release = await run("setup", { tasks: [{ ...task, 类型: "测试", 候选包: "app.pkg", 平台: "Linux" }], repos }, { task: "t1", runtime: "m1" }, () => exited(made({ package: { name: "app.pkg", sha256: "d".repeat(64) } })));
  deepEqual([request(release.calls[0]).args.package, request(release.calls[0]).args.subject, release.results.tasks[0].包摘要], [{ name: "app.pkg" }, undefined, "d".repeat(64)]);
  await rejects(run("setup", { tasks: [{ ...review, 对象仓库: "site" }], repos }, { task: "t1", runtime: "m1" }, () => exited(made())), /site 没有参与开发/);
});

Deno.test("plan: lines are kept by their number, finished ones stay as they are, what should go is only proposed", async () => {
  const todos = [
    { _id: "d1", 标识: "k1", 任务: task.标识, 任务项: "补重试", 状态: "待办" }, { _id: "d2", 标识: "k2", 任务: task.标识, 任务项: "写测试", 状态: "已完成" },
    { _id: "d3", 标识: "k3", 任务: "0.9.0/登录", 任务项: "另一个版本的", 状态: "待办" },
  ];
  const said = "好的\n```json\n" + JSON.stringify({ summary: "两步", todos: [{ id: "k1", title: "补重试（一次）", detail: "改 app" }, { id: "k2", title: "改写已完成的" }, { title: "更新文档" }], drop: ["k1", "k3"] }) + "\n```";
  const { calls, results } = await run("plan", { tasks: [ready], prompts, todos }, { task: "t1", hint: "小步", agent: "codex", runtime: "m1" }, () => exited({ report: said, repos: [], changed: false }));
  await rejects(run("plan", { tasks: [ready], prompts, todos }, { task: "t1", runtime: "m1" }, () => exited({ report: said, repos: [], changed: true })), /没有采用这份计划/);
  const { args } = request(calls[0]);
  equal(args.mode, "report");
  match(args.prompt, /k1[\s\S]*k2/);
  equal(args.prompt.includes("另一个版本的"), false);
  deepEqual(results.todos.map((todo) => [todo._id, todo.任务项]), [["d1", "补重试（一次）"], [undefined, "更新文档"]]);
  match(results.ops[0].报告, /建议去掉，由你决定：\n- 补重试\n\n设备：/);
  await rejects(run("plan", { tasks: [ready], prompts, todos }, { task: "t1", runtime: "m1" }, () => exited({ report: "我没有计划", repos: [] })), /没有得到计划/);
  await rejects(run("plan", { tasks: [task], prompts, todos }, { task: "t1", runtime: "m1" }, () => exited({})), /先准备开发环境/);
});

Deno.test("run: one line on the task's own machine; a report leaves the code alone; nothing is finished without the person", async () => {
  const todos = [{ _id: "d1", 标识: "k1", 任务: task.标识, 任务项: "补重试", 要求: "只试一次", 状态: "待办" }, { _id: "d3", 标识: "k3", 任务: "0.9.0/登录", 任务项: "别的", 状态: "待办" }];
  const given = { tasks: [ready], prompts, todos, files: listed };
  const params = { task: "t1", todo: "d1", mode: "修改代码", hint: "只改 app", agent: "claude", runtime: "m1" };
  const state = { report: "改好了", changed: true, command: "claude -p --model opus", repos: [{ name: "app", head: "b".repeat(40), commits: ["b1b1b1b 补重试"], ahead: 1, unpushed: null, dirty: false }] };
  const { calls, results } = await run("run", given, params, () => exited(state));
  deepEqual(request(calls[0]).args, { owner: "w1/0.8.0/登录", files: [{ name: "app.env", repo: "app", path: ".env", required: true }], dir: "0.8.0/login", agent: "claude", mode: "change", prompt: "做 补重试\n只试一次，只改 app，feature/0.8.0/login", repos: ready.仓库清单 });
  deepEqual([results.todos[0]._id, results.todos[0].状态, results.tasks[0].状态], ["d1", "待确认", "待确认"]);
  match(results.ops[0].报告, /改好了\n\n设备：devbox（Linux 7）\n[\s\S]*执行命令：claude -p --model opus\n- app　b{40}　新增 1 个提交\n  - b1b1b1b 补重试/);
  // every line is to end in a commit: the line says which, and the task how far its branch is
  match(results.todos[0].结果, /^有 1 个新提交，待确认\n- app　b1b1b1b 补重试\n改好了$/);
  deepEqual([results.tasks[0].提交数, results.tasks[0].推送, results.ops[0].执行者], [1, "还没有推送", "claude"]);
  const loose = await run("run", given, params, () => exited({ ...state, repos: [{ ...state.repos[0], commits: [], dirty: true }] }));
  equal(loose.results.ops[0].结果, "有改动，但没有提交，待确认");
  const report = await run("run", { ...given, tasks: [{ ...ready, 类型: "测试" }] }, { ...params, todo: undefined, mode: "只产出报告" }, () => exited({ ...state, changed: false, report: "通过" }));
  deepEqual(report.results.todos, []);
  equal(request(report.calls[0]).args.prompt, "测 登录失败时重试");
  await rejects(run("run", given, { ...params, mode: "只产出报告" }, () => exited(state)), /代码有变化/);
  await rejects(run("run", given, { ...params, todo: "d3" }, () => exited(state)), /不属于这个任务/);
  await rejects(run("run", given, { ...params, runtime: "m2" }, () => exited(state)), /目录在「devbox」上/);
  await rejects(run("run", { ...given, tasks: [{ ...ready, 环境: "缺少私有文件：app.env" }] }, params, () => exited(state)), /缺少私有文件：app.env/);
});

Deno.test("run: a review and a test say which commit and which package they were about, and stop when it moved", async () => {
  const head = "c".repeat(40);
  const looked = { ...ready, 类型: "Review", 分支: "", 对象仓库: "app", PR: 7, 提交: head, 当前提交: head };
  const given = { tasks: [looked], prompts, pulls: [{ _id: "x", 仓库: "app", 编号: 7, 提交: head }] };
  const params = { task: "t1", mode: "只产出报告", hint: "", agent: "codex", runtime: "m1" };
  const state = { report: "没有问题", changed: false, repos: [{ name: "app", head, commits: [], dirty: false }] };
  const { calls, results } = await run("run", given, params, () => exited(state));
  deepEqual([request(calls[0]).args.subject, request(calls[0]).args.prompt], [{ repo: "app", commit: head }, "审 仓库 app 的 PR #7，提交 " + head]);
  match(results.ops[0].报告, /检查的对象：仓库 app 的 PR #7，提交 c{40}/);
  await rejects(run("run", { ...given, pulls: [{ _id: "x", 仓库: "app", 编号: 7, 提交: "d".repeat(40) }] }, params, () => exited(state)), /已有新提交 dddddddddddd/);
  await rejects(run("run", given, { ...params, mode: "修改代码" }, () => exited(state)), /没有开发分支/);
  const candidate = { name: "app.pkg", sha256: "e".repeat(64) };
  const tested = await run("run", { tasks: [{ ...looked, 类型: "测试", PR: null, 候选包: candidate.name, 包摘要: candidate.sha256 }], prompts }, params, () => exited({ ...state, package: candidate }));
  // the machine puts the place in, also when the prompt does not name it
  deepEqual([request(tested.calls[0]).args.package, /对象：仓库 app 的提交 c{40}\n\n候选包：\{\{候选包\}\}$/.test(request(tested.calls[0]).args.prompt)], [candidate, true]);
  match(tested.results.ops[0].报告, /候选包：app.pkg　sha256 e{64}/);
  await rejects(run("run", { ...given, tasks: [{ ...looked, 环境: "要重新准备" }] }, params, () => exited(state)), /要重新准备/);
});

Deno.test("run: the model and the effort asked for go to the machine; a line done again takes what was done and said of it along", async () => {
  const todos = [{ _id: "d1", 标识: "k1", 任务: task.标识, 任务项: "补重试", 状态: "待确认", 结果: "旧结果" }];
  const ops = [
    { _id: "o1", 运行: "run0", TODO: "d1", 时间: "2026-01-01T08:00:00Z", 结果: "有 1 个新提交，待确认", 报告: "第一次改好了", 附加意图: "小步", 执行者: "claude · opus" },
    { _id: "o2", 运行: "run9", TODO: "d9", 时间: "2026-01-01T09:00:00Z", 结果: "别的 TODO", 报告: "不相干" }, { _id: "o3", 运行: "run1", TODO: "d1", 操作: "执行" },
  ];
  const params = { task: "t1", todo: "d1", mode: "修改代码", agent: "claude", model: "opus", effort: "high", runtime: "m1", discussion: "[2026-01-01 10:00] ann：重试间隔太短" };
  const state = { report: "好", changed: true, repos: [{ name: "app", head: "b".repeat(40), commits: ["c2 加长间隔"], ahead: 2, unpushed: 1, dirty: false }] };
  const { calls, results } = await run("run", { tasks: [ready], prompts, todos, ops }, params, () => exited(state));
  const { args } = request(calls[0]);
  deepEqual([args.agent, args.model, args.effort], ["claude", "opus", "high"]);
  match(args.prompt, /^做 补重试\n\n\n这一项以前做过。[^\n]*\n\n以前的结果：\n\n\[2026-01-01 08:00\] claude · opus　附加意图：小步　有 1 个新提交，待确认\n第一次改好了\n\n讨论：\n\n\[2026-01-01 10:00\] ann：重试间隔太短，/);
  equal(args.prompt.includes("不相干"), false);
  deepEqual([results.ops[0].执行者, results.tasks[0].提交数, results.tasks[0].推送], ["claude · opus · high", 2, "有 1 个提交没有推送"]);
  // nothing said and no run on record: what the line itself keeps of the last time
  const kept = await run("run", { tasks: [ready], prompts, todos }, { ...params, discussion: undefined, effort: "默认", model: undefined }, () => exited(state));
  deepEqual([/以前的结果：\n\n旧结果，/.test(request(kept.calls[0]).args.prompt), "effort" in request(kept.calls[0]).args, "model" in request(kept.calls[0]).args], [true, false, false]);
  const first = await run("run", { tasks: [ready], prompts, todos: [{ ...todos[0], 结果: undefined }] }, { ...params, discussion: undefined }, () => exited(state));
  match(request(first.calls[0]).args.prompt, /^做 补重试，/);
});

Deno.test("push: the branch of a task goes to origin when a person asks, and the task says how far it is", async () => {
  const state = { pushed: ["app"], repos: [{ name: "app", head: "b".repeat(40), ahead: 3, unpushed: 0, dirty: false }] };
  const compare = "https://github.com/acme/app/compare/main...feature/0.8.0/login";
  const { calls, results } = await run("push", { tasks: [{ ...ready, "在 GitHub 上对比": compare }] }, { task: "t1", runtime: "m1" }, () => exited(state));
  deepEqual([request(calls[0]).action, request(calls[0]).args.dir, calls[0].runtime], ["push", "0.8.0/login", "m1"]);
  deepEqual([results.tasks[0].提交数, results.tasks[0].推送, results.ops[0].操作, results.ops[0].结果], [3, "已推送 bbbbbbbbbbbb", "推送分支", "已推送 bbbbbbbbbbbb"]);
  equal(results.ops[0].报告.includes("已推送到 origin：app\n在 GitHub 上对比：" + compare), true);
  await rejects(run("push", { tasks: [{ ...ready, 分支: "" }] }, { task: "t1", runtime: "m1" }, () => exited(state)), /没有开发分支/);
  await rejects(run("push", { tasks: [ready] }, { task: "t1", runtime: "m2" }, () => exited(state)), /目录在「devbox」上/);
});

const issue = (仓库: string, 编号: number, 正文: string) => ({ _id: 仓库 + 编号, 仓库, 编号, 标题: "I" + 编号, 地址: `https://github.com/acme/${仓库}/issues/${编号}`, 状态: "open", 正文 });

Deno.test("plan and run: the Issues a task names go along as they were synced, what is asked now first", async () => {
  const from = { ...ready, 仓库清单: [...ready.仓库清单, { name: "sdk", role: "sibling", dir: "sdk" }], 来源: "app #2 https://github.com/acme/app/issues/2\nsdk #3\n便签：慢" };
  const issues = [issue("app", 2, "二"), issue("sdk", 3, "三"), issue("app", 3, "别的"), issue("app", 22, "别的"), issue("app", 7, "七")];
  const todos = [{ _id: "d1", 标识: "k1", 任务: task.标识, 任务项: "修复 #7", 状态: "待办" }];
  const params = { task: "t1", todo: "d1", mode: "修改代码", agent: "claude", runtime: "m1" };
  const done = () => exited({ report: "好", changed: true, repos: [{ name: "app", head: "b".repeat(40) }], denied: ["Bash：gh issue view 7"] });
  const ran = await run("run", { tasks: [from], prompts, todos, issues }, params, done);
  const { prompt } = request(ran.calls[0]).args;
  deepEqual([...prompt.matchAll(/^### (.*)\n(.*)\n\n(.*)$/gm)].map((m: string[]) => m.slice(1)), [
    ["app #7　I7（open）", "https://github.com/acme/app/issues/7", "七"], ["app #2　I2（open）", "https://github.com/acme/app/issues/2", "二"], ["sdk #3　I3（open）", "https://github.com/acme/sdk/issues/3", "三"],
  ]);
  match(prompt, /^做 修复 #7/);
  equal(ran.results.ops[0].结果, "有改动，但没有提交，待确认，1 个命令没有授权");
  match(ran.results.ops[0].报告, /没有授权[^\n]*\n- Bash：gh issue view 7\n\n设备：/);
  // the plan keeps how it is to be answered as the last it says
  const plan = await run("plan", { tasks: [from], prompts, issues }, { task: "t1", agent: "codex", runtime: "m1" }, () => exited({ report: '{"todos":[{"title":"一"}]}', repos: [] }));
  match(request(plan.calls[0]).args.prompt, /### sdk #3[\s\S]*只输出一个 JSON 对象[^#]*$/);
});

Deno.test("plan and run: many long Issues stay within what Windows starts a program with", async () => {
  const issues = Array.from({ length: 12 }, (_, i) => issue("app", i + 1, i % 2 ? "短" : '"\\"\n'.repeat(1500)));
  const todos = [{ _id: "d1", 标识: "k1", 任务: task.标识, 任务项: "修复 #1", 状态: "待办" }];
  const from = { ...ready, 来源: issues.map((one) => one.地址).join("\n") };
  const { calls } = await run("run", { tasks: [from], prompts, todos, issues }, { task: "t1", todo: "d1", mode: "修改代码", agent: "claude", runtime: "m1" }, () => exited({ report: "好", repos: [] }));
  // as Windows writes one argument
  const length = calls[0].argv[0].replace(/(\\*)"/g, '$1$1\\"').length;
  equal(length > 27000 && length < 31000, true, String(length));
  const { prompt } = request(calls[0]).args;
  equal([...prompt.matchAll(/^### /gm)].length, 12);
  equal([...prompt.matchAll(/\n短(?=\n|$)/g)].length, 6);
  match(prompt, /太长，后面略去/);
});

/** What was asked of `gh`: the repository, its variables and the query. */
function asked({ name, argv }: Call): Row {
  equal(name, "gh");
  const values: Row = Object.fromEntries(argv.flatMap((arg, i) => argv[i - 1] === "-f" ? [[arg.slice(0, arg.indexOf("=")), arg.slice(arg.indexOf("=") + 1)]] : []));
  for (const name of Object.keys(values)) if (name !== "query") match(values.query, new RegExp("^query\\([^)]*\\$" + name + ": "));
  return values;
}
const github = (repository: Row) => exited({ data: { repository } });

Deno.test("Issues: only the marked repositories, a page at a time; read on where the last run stopped", async () => {
  const repos = [{ _id: "r1", 名称: "app", 地址: "https://github.com/acme/app", "同步 Issue": true }, { _id: "r2", 名称: "sdk", 地址: "https://github.com/acme/sdk.git" }];
  const issue = (number: number, more: Row = {}) => ({ number, title: "I" + number, url: "u" + number, state: "OPEN", body: "", updatedAt: "2026-01-01T00:00:0" + number + "Z", author: { login: "ann" }, ...more });
  const page = (id: string, nodes: Row[], endCursor = "") => github({ id, issues: { nodes, pageInfo: { hasNextPage: Boolean(endCursor), endCursor } } });
  const seen = [{ _id: "i1", 标识: "R#1", 标题: "I1", 状态: "open", 正文: "" }];
  const got = await run("issues", { repos, issues: seen }, {}, (call) => asked(call).after ? page("R", [issue(4)]) : page("R", [issue(1), issue(2)], "c1"));
  deepEqual(got.calls.map(asked).map(({ owner, name, after, since }) => [owner, name, after, since]), [["acme", "app", undefined, undefined], ["acme", "app", "c1", undefined]]);
  // the first time only what is open; a call names no machine: the run's own is used
  deepEqual([/states: OPEN/.test(asked(got.calls[0]).query), "runtime" in got.calls[0]], [true, false]);
  deepEqual(got.results.issues.map((row) => [row.标识, row.状态, row.作者]), [["R#2", "open", "ann"], ["R#4", "open", "ann"]]);
  deepEqual([got.results.repos[0].同步结果, got.results.repos[0].已同步到, got.results.repos[0].续读位置], ["新增 2，更新 0", "2026-01-01T00:00:04Z", ""]);
  const later = await run("issues", { repos: [{ ...repos[0], 已同步到: "2026-01-01T00:02:00Z" }], issues: seen }, {}, () => page("R", [issue(1, { state: "CLOSED" }), issue(2, { state: "CLOSED" })]));
  deepEqual([asked(later.calls[0]).since, /states: OPEN/.test(asked(later.calls[0]).query)], ["2026-01-01T00:01:00Z", false]);
  deepEqual(later.results.issues.map((row) => [row.标识, row.状态]), [["R#1", "closed"]]);
  // what was read before a failure is kept, with the place to read on from
  let calls = 0;
  const cut = await run("issues", { repos, issues: [] }, {}, () => calls++ ? exited({}, { exit_code: 1, stderr: "gh: 502" }) : page("R", [issue(1)], "c1"));
  deepEqual([cut.results.issues.length, cut.results.repos[0].同步结果, cut.results.repos[0].已同步到, cut.results.repos[0].续读位置], [1, "失败：退出码 1　gh: 502", "", "c1"]);
  const on = await run("issues", { repos: [{ ...repos[0], 续读位置: "c1" }], issues: [] }, {}, () => page("R", [issue(3)]));
  equal(asked(on.calls[0]).after, "c1");
  // opened again it is the same row, and what a person wrote beside it is not in what is written
  const reopened = await run("issues", { repos, issues: [{ ...seen[0], 状态: "closed", 人工补充: "先看超时", 处理: "已整理" }] }, {}, () => page("R", [issue(1)]));
  deepEqual(reopened.results.issues.map((row) => [row.标识, row.状态, "人工补充" in row, "处理" in row]), [["R#1", "open", false, false]]);
  // one that moved to the end while it was read is one row; the same number in another repository is another Issue
  const both = await run("issues", { repos: repos.map((repo) => ({ ...repo, "同步 Issue": true })), issues: [] }, {}, (call) => asked(call).name === "app" ? asked(call).after ? page("R", [issue(1, { title: "new" })]) : page("R", [issue(1)], "c1") : page("S", [issue(1)]));
  deepEqual(both.results.issues.map((row) => [row.标识, row.标题, row.仓库]), [["R#1", "new", "app"], ["S#1", "I1", "sdk"]]);
  const none = await run("issues", { repos, issues: [] }, {}, () => ({ state: "start_failed", error: { detail: "gh did not start on Dev: No such file" } }));
  match(none.results.repos[0].同步结果, /^失败：gh did not start.*请在这台机器上安装 GitHub 命令行 gh 并登录/);
});

Deno.test("pull requests: they go to the version of their branch, and what is no longer open is asked for once", async () => {
  const repos = [{ _id: "r1", 名称: "app", 地址: "https://github.com/acme/app", "同步 PR": true }, { _id: "r2", 名称: "sdk", 地址: "https://github.com/acme/sdk" }];
  const pull = (number: number, headRefName: string, state = "OPEN") => ({ number, state, title: "P" + number, headRefName, baseRefName: "main", headRefOid: "c", url: "p", isDraft: false, updatedAt: "2026-01-01T00:00:00Z", author: null });
  const page = (id: string, nodes: Row[], endCursor = "") => github({ id, pullRequests: { nodes, pageInfo: { hasNextPage: Boolean(endCursor), endCursor } } });
  const given = {
    repos: [...repos, { _id: "r3", 名称: "web", 地址: "https://github.com/acme/web", "同步 PR": true }], tasks: [ready], versions: [{ _id: "v1", 标识: "0.9.0", 默认: true }], pulls: [{ _id: "x", 标识: "R#1", 标题: "P1", 状态: "待 Review", 仓库: "app", 编号: 1, 提交: "c", 版本: "0.7.0" }],
  };
  // the same number and the same branch in another repository are another pull request
  const answer = (call: Call) => {
    const { name, after, query } = asked(call);
    if (query.includes("p1: pullRequest(number: 1)")) return github({ id: "R", p1: pull(1, "old", "MERGED") });
    if (name === "web") return page("W", [pull(2, ready.分支), pull(3, "other")]);
    return after ? page("R", [pull(3, "other")]) : page("R", [pull(2, ready.分支)], "c1");
  };
  const byDefault = await run("pulls", given, {}, answer);
  equal(byDefault.calls.length, 4);
  deepEqual(byDefault.results.pulls.map((row) => [row.标识, row.状态, row.版本]), [["R#2", "待 Review", "0.8.0"], ["R#3", "待 Review", "0.9.0"], ["R#1", "已合并", "0.7.0"], ["W#2", "待 Review", "0.9.0"], ["W#3", "待 Review", "0.9.0"]]);
  const here = await run("pulls", given, { version: "0.7.0" }, answer);
  deepEqual(here.results.pulls.map((row) => row.版本), ["0.8.0", "0.7.0", "0.7.0", "0.7.0", "0.7.0"]);
  const none = await run("pulls", { ...given, versions: [{ _id: "v1", 标识: "0.9.0", 默认: true, 隐藏: true }] }, {}, answer);
  equal(none.results.pulls[1].版本, "");
  await rejects(run("pulls", { ...given, repos: [{ ...repos[0], 地址: "http://example.test/x" }] }, {}, answer), /地址应写成/);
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

Deno.test("front: a run that was cancelled, one that was interrupted and one that failed are told apart in the record", async () => {
  const ending = new Function(await Deno.readTextFile(new URL("./front/lib.js", import.meta.url)) + "\nreturn ending")();
  deepEqual(["cancelled", "interrupted", "failed"].map((state) => ending({ state, error: { detail: "x" } }).结果), ["已取消", "已中断", "失败"]);
  equal(ending({ state: "failed", error: { detail: "额度用完了" } }).报告, "额度用完了");
});
