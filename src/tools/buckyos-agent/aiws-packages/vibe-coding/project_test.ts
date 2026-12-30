import assert from "node:assert/strict";
import { Bench, type Row, sh } from "./macros_testkit.ts";
import { configuration, deliveryList, finalCheck, readPlan } from "./src/workflow.mjs";

const app = "acme/workbench-app", sdk = "acme/workbench-sdk";
const script = `#!/usr/bin/python3
import json, sys
p = json.load(sys.stdin)
if p["phase"] == "plan":
    if len(sys.argv) == 1:
        repos = [{"name":"app","repo":"acme/workbench-app","base":"main","role":"write"},
                 {"name":"sdk","repo":"acme/workbench-sdk","base":"dev","role":"read"}]
    else:
        repos = p["repos"]
    print(json.dumps({"repos":repos, "cwd":"."}))
`;
const check = "grep -q ok app.txt\n";

async function fixture() {
  const b = await Bench.start();
  await b.repo(app, "main", {
    ".aiws/prepare": script,
    "app.txt": "ok\n",
    "AGENTS.md": "Check the code before answering.",
    ".aiws/verify.sh": check,
    ".aiws/integration.sh": "cmp app.txt ../sdk/app.txt\n",
  });
  await b.repo(sdk, "dev", { "app.txt": "ok\n", ".aiws/verify.sh": check });
  b.tables.repos = [{ _id: "app", 仓库: "app", "GitHub URL": "https://github.com/" + app, 目标分支: "main", "主 Issue": true }];
  b.tables.policy = [{ _id: "policy", 工作区: "Demo", 产品主仓: "app", 版本ID: "v1" }];
  b.tables.items.push({ _id: "n", 编号: "N-1", 标题: "导出", 类型: "需求", 阶段: "需求文档", 文档: "doc" });
  b.docs.doc = "# 导出";
  b.notes.note = { body: "添加导出" };
  return b;
}

const parse = (s: string) => JSON.parse(s);
async function sync(b: Bench) {
  const row = b.tables.policy[0];
  await b.run("project", { mode: "preview" });
  assert.equal(parse(row.项目预览).repos.length, 0);
  const { entry } = parse(row.项目预览);
  await assert.rejects(b.run("project", { mode: "approve", entry: "0".repeat(40) }), /重新预览/);
  await b.run("project", { mode: "approve", entry });
  assert.deepEqual(parse(row.项目预览).repos.map((r: Row) => r.name), ["app", "sdk"]);
  await b.run("project", { mode: "sync", entry });
  return parse(row.版本目录);
}

const params = { project: "policy", need: "n", prompt: "查看源码" };

Deno.test("Project · only dev and two local checkouts, one approved process per operation", async () => {
  const b = await fixture();
  try {
    b.devices = { dev: b.devices.dev };
    b.checkouts = { [app]: b.dir + "/seed/" + app, [sdk]: b.dir + "/seed/" + sdk };
    await Deno.rename(b.dir + "/github", b.dir + "/offline");
    await Deno.writeTextFile(b.checkouts[app] + "/local.txt", "unsent");
    const project = await sync(b);
    assert.deepEqual(b.calls.map((c) => [c.alias, c.action, c.params.mode]), [
      ["dev", "project", "preview"], ["dev", "project", "preview"], ["dev", "project", "sync"],
    ]);
    assert.equal(project.entry, await sh(b.checkouts[app], "git", "rev-parse", "HEAD"));
    assert.equal(await Deno.readTextFile(b.checkouts[app] + "/local.txt"), "unsent");
    await assert.rejects(Deno.stat(b.root("dev") + "/artifacts"), Deno.errors.NotFound);
    const { params: args } = b.calls[0];
    for (const request of [
      { action: "push", args },
      { action: "project", args: { ...args, cwd: "/" } },
      { action: "project", args: { ...args, repos: [{ ...args.repos[0], repo: "acme/hidden" }] } },
      { action: "project", args: { ...args, repos: [{ ...args.repos[0], artifact: { id: "a".repeat(64) } }] } },
      { action: "project", args: { ...args, version: "../../outside" } },
      { action: "project", args, workspace_id: "other" },
    ]) {
      const response = await b.external("dev", { ...request, run_id: "invalid" });
      assert.notEqual(response.exit_code, 0);
      assert.equal(response.stdout, "");
    }
  } finally {
    await b.close();
  }
});

Deno.test("Project · retry a missing repository grant on the trusted commit and original development device", async () => {
  const b = await fixture();
  try {
    const scope = { ...b.env, AIWS_REPOS: app };
    Object.defineProperty(b, "env", { value: scope });
    const row = b.tables.policy[0];
    await b.run("project", { mode: "preview" });
    const { entry, runtime, repos } = parse(row.项目预览);
    assert.deepEqual(repos, []);
    await b.run("project", { mode: "approve", entry });
    assert.deepEqual(parse(row.项目预览).missing, [sdk]);
    await assert.rejects(b.run("project", { mode: "sync", entry }), /仓库授权/);
    const seed = b.dir + "/seed/" + app;
    await sh(seed, "git", "-c", "user.name=Seed", "-c", "user.email=seed@example.com", "commit", "--allow-empty", "-m", "later");
    await sh(seed, "git", "push", b.dir + "/github/origin/" + app + ".git", "main");
    const later = await sh(seed, "git", "rev-parse", "HEAD");
    assert.notEqual(later, entry);
    await assert.rejects(b.run("project", { mode: "approve", entry: later }), /重新预览/);
    scope.AIWS_REPOS = app + "," + sdk;
    b.devices.dev.node = "did:dev:other";
    await assert.rejects(b.run("project", { mode: "approve", entry }), /设备/);
    delete b.devices.dev.node;
    assert.deepEqual(parse(row.项目预览).missing, [sdk]);
    await b.run("project", { mode: "approve", entry });
    assert.equal(b.calls.at(-1)?.params.repos[0].sha, entry);
    assert.equal(b.calls.at(-1)?.params.resume, runtime);
    const preview = parse(row.项目预览);
    assert.equal(preview.entry, entry);
    assert.deepEqual(preview.missing, []);
    assert.equal(Boolean(row.版本目录), false);
    await assert.rejects(b.run("project", { mode: "approve", entry }), /直接同步/);
    await b.run("project", { mode: "sync", entry });
    assert.equal(parse(row.版本目录).entry, entry);
    await b.run("project", { mode: "preview" });
    assert.equal(parse(row.项目预览).entry, later);
    assert.deepEqual(parse(row.项目预览).repos, []);
  } finally {
    await b.close();
  }
});

async function split(b: Bench, role = "write") {
  await b.agent({
    answer: { plan: [{
      title: "双仓改动",
      task: "export-csv",
      os: "linux",
      repos: [{ name: "app", role: "write", branch: "feature/export" }, { name: "sdk", role, ...(role === "write" ? { branch: "feature/export" } : {}) }],
    }] },
  });
  await b.run("develop", params);
  return b.tables.plan[0];
}

Deno.test("Project · one pinned version for three analyses, one task, two commits and two idempotent PRs", async () => {
  const b = await fixture();
  try {
    const project = await sync(b);
    const initial = b.calls.length;
    await b.agent({ answer: { requirements: [{ title: "导出", sources: ["note"], body: "导出" }] } }, { answer: { document: "新需求", changes: ["导出"] } });
    await b.run("draft", params);
    await b.run("plan", params);
    const row = await split(b);
    assert.equal(b.calls.slice(initial).filter((c) => c.action === "prepare").length, 0);
    assert.deepEqual((await b.prompts()).map((p) => p.cwd), Array(3).fill(project.directory));
    for (const repo of project.repos) {
      assert.equal(await sh(repo.directory, "git", "rev-parse", "HEAD"), repo.sha);
      assert.equal(await sh(repo.directory, "git", "for-each-ref", "--format=%(refname)", "refs/heads"), "");
    }
    assert.ok((await b.prompts()).every((p) => p.prompt.includes("Check the code before answering.")));
    await b.run("start", params);
    const todo = row._id;
    await b.agent({ files: { "app/app.txt": "ok export\n", "sdk/app.txt": "ok export\n" }, answer: { status: "done", summary: "导出" } });
    const run = b.external.bind(b);
    let drop = true;
    b.external = async (alias, request) => {
      const receipt = await run(alias, request);
      if (drop && receipt.exit_code === 0 && request.args.mode === "develop") {
        drop = false;
        return { ...receipt, stdout_truncated: true };
      }
      return receipt;
    };
    await assert.rejects(b.run("step", { todo }), /截断/);
    const attempts = (await b.prompts()).length;
    await b.run("step", { todo });
    assert.equal((await b.prompts()).length, attempts);
    assert.equal(row.执行状态, "待确认");
    const records = parse(row.仓库清单);
    assert.ok(records.every((r: Row) => r.verified && r.head !== r.sha));
    assert.ok(b.calls.every((c) => c.alias === "dev" && !["bundle", "accept", "copy"].includes(c.action)));
    row.状态 = "已完成";
    await b.run("verify", params);
    const checks = b.tables.verify;
    assert.equal(checks[0].结论, "通过", checks[0].报告);
    const items = readPlan(configuration(b.tables.repos, b.tables.policy), b.tables.plan);
    const final = finalCheck(items, checks, b.docs.doc);
    assert.ok(final.ok && final.bases);
    const list = deliveryList(items, final.bases);
    assert.deepEqual(list.map((r: Row) => r.repo), [app, sdk]);
    b.tables.deliveries = [{
      _id: "d", 交付标识: "deliver-csv", 需求: "n", 需求标题: "导出", 验收: "通过", 交付状态: "待创建", 主仓库: app, "草稿 PR": false,
      交付清单: JSON.stringify(list), 正文: "# 导出", 验证记录: checks[0].运行, 版本摘要: checks[0].版本摘要,
    }];
    for (let i = 0; i < 2; i++) await b.run("pr", { delivery: "d" });
    const { repos } = await b.github();
    assert.equal(repos[app].issues.filter((i: Row) => !i.pull).length, 1);
    for (const repo of records) {
      assert.equal(repos[repo.repo].pulls.length, 1);
      assert.equal(repos[repo.repo].pulls[0].sha, repo.head);
    }
    assert.equal(b.tables.repos.length, 1);
    await b.run("scan-pr");
    const cards = b.tables.items.filter((r) => r.类型 === "PR");
    assert.equal(cards.length, 2);
    const card = cards.find((r) => r.仓库 === "sdk")!;
    await b.agent({ answer: { verdict: "可以合入", scope: "SDK" } });
    await b.run("audit", { pull: card._id, prompt: "审查 {{仓库}}" });
    assert.equal(card.已审提交, records[1].head);
    b.tables.repos[0].目标分支 = "feature/export";
    await assert.rejects(b.run("project", { mode: "preview" }), /任务分支不能用作/);
    b.tables.repos[0].目标分支 = "main";
    await assert.rejects(b.run("lifecycle", { todo, mode: "reclaim" }), /检查过/);
    await b.run("lifecycle", { todo, mode: "inspect" });
    await b.run("lifecycle", { todo, mode: "reclaim" });
    for (const r of records) {
      await assert.rejects(Deno.stat(r.directory), Deno.errors.NotFound);
      assert.ok((await Deno.stat(r.cache)).isDirectory);
      assert.equal(await sh(r.cache, "git", "rev-parse", "refs/heads/" + r.branch), r.head);
    }
  } finally {
    await b.close();
  }
});

Deno.test("Project · compare versions before approval, resume edits on the old version, verify the pinned dependency", async () => {
  const b = await fixture();
  try {
    const original = await sync(b);
    const row = await split(b, "read");
    b.tables.policy[0].版本ID = "v2";
    const second = await sync(b);
    assert.notEqual(second.directory, original.directory);
    assert.equal(second.repos[1].cache, original.repos[1].cache);
    await assert.rejects(b.run("start", params), /沿用原基线/);
    await b.run("start", { ...params, keep: "original" });
    const todo = row._id;
    await b.agent({ files: { "app/new.txt": "draft" }, answer: { status: "needs_input", questions: ["继续？"] } });
    await b.run("step", { todo });
    assert.match(row.未提交, /1 个/);
    const root = parse(row.项目基线).directory;
    assert.match(root, /versions\/v1\/tasks\/export-csv$/);
    await assert.rejects(b.run("lifecycle", { todo, mode: "handoff" }), /本机文件/);
    row.任务 = "重命名";
    await b.agent({ files: { "app/continued.txt": "OK" }, answer: { status: "done", summary: "完成" } });
    await b.run("step", { todo });
    assert.equal(await Deno.readTextFile(root + "/app/new.txt"), "draft");
    assert.equal(parse(row.项目基线).directory, root);
    assert.equal(await sh(root + "/sdk", "git", "rev-parse", "HEAD"), original.repos[1].sha);
    row.状态 = "已完成";
    await b.run("verify", params);
    assert.equal(b.tables.verify[0].结论, "通过");
    assert.equal(b.calls.findLast((c) => c.action === "verify")?.params.repos[1].branches.length, 0);
    const items = readPlan(configuration(b.tables.repos, b.tables.policy), b.tables.plan);
    const final = finalCheck(items, b.tables.verify, b.docs.doc);
    assert.ok(final.ok && final.bases);
    assert.equal(deliveryList(items, final.bases).length, 1);
  } finally {
    await b.close();
  }
});
