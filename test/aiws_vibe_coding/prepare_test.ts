import assert from "node:assert/strict";
import { userInfo } from "node:os";
import { Bench, type Row, sh } from "../../src/tools/buckyos-agent/aiws-packages/vibe-coding/macros_testkit.ts";

const names = ["buckyos", "buckyos-websdk", "cyfs-gateway"];
const primary = names[0];
const paths = names.map((name) => "buckyos/" + name);

class Product extends Bench {
  grants = [paths[0]];

  override get env() {
    return { ...super.env, AIWS_REPOS: this.grants.join(",") };
  }

  async invoke(id: string, args: Row) {
    const result = await this.job(id === "github.bundle" ? "github" : "dev", {
      id,
      version: 1,
      trigger: "manual",
      operation_id: crypto.randomUUID(),
      run_id: crypto.randomUUID(),
      args,
    });
    if (!result.ok) throw Error(result.error.message);
    return result.result;
  }

  async bundle(repo: string) {
    const { artifact, sha } = await this.invoke("github.bundle", { repo, base: "main", branches: [] });
    await Deno.mkdir(this.root("dev") + "/artifacts", { recursive: true });
    await Deno.copyFile(this.root("github") + "/artifacts/" + artifact.id, this.root("dev") + "/artifacts/" + artifact.id);
    return { sha, artifact };
  }
}

Deno.test({
  name: "BuckyOS product entry discovers sibling repositories and runs approved single and joint tasks",
  ignore: Deno.build.os !== "linux" || userInfo().uid === 0,
  async fn() {
    const bench = new Product((await Bench.start()).dir);
    try {
      const script = await Deno.readTextFile(new URL("../../.aiws/prepare", import.meta.url));
      const instructions = await Deno.readTextFile(new URL("../../AGENTS.md", import.meta.url));
      await bench.repo(paths[0], "main", { ".aiws/prepare": script, "AGENTS.md": instructions, "src/buckyos-build.py": "" });
      await bench.repo(paths[1], "main", { "package.json": "{}" });
      await bench.repo(paths[2], "main", { "src/Cargo.toml": "" });
      const product = await bench.bundle(paths[0]);
      const entry = product.sha;
      const run = (mode: string, args: Row) => bench.invoke("coding.project", { mode, primary, version: "v071", entry, ...args });
      const preview = { repos: [{ name: primary, repo: paths[0], base: "main", ...product }] };
      assert.equal((await run("preview", { ...preview, entry: undefined })).approval, entry);
      assert.deepEqual((await run("preview", preview)).missing, paths.slice(1));
      bench.grants = paths;
      const plan = await run("preview", preview);
      assert.deepEqual(plan.missing, []);
      assert.equal(plan.cwd, ".");
      const pinned: Row[] = [];
      for (const { name, repo, base, role } of plan.repos) {
        pinned.push({ name, repo, base, role, ...await bench.bundle(repo) });
      }
      const version = await run("sync", { repos: pinned, start: "." });
      assert.deepEqual(version.repos.map((r: Row) => r.name), names);
      for (const { directory, name, sha } of version.repos) {
        assert.equal(directory, version.directory + "/" + name);
        assert.equal(await sh(directory, "git", "rev-parse", "HEAD"), sha);
      }
      for (const joint of [false, true]) {
        const task = joint ? "sdk-timeout" : "single-fix";
        const request = {
          task,
          worktree: task + "-id",
          description: JSON.stringify({ title: task, prompt: "repair", checks: [] }),
          repos: pinned.map(({ artifact, ...r }, i) => ({
            ...r,
            role: i === 0 || (joint && i === 1) ? "write" : i === 1 ? "read" : "skip",
            ...(i === 0 ? { artifact } : {}),
          })),
        };
        const planned = await run("plan", request);
        assert.equal(planned.cwd, joint ? "." : primary);
        const repos = planned.repos.map(({ name, repo, base, sha, role, branch }: Row, i: number) => ({
          name,
          repo,
          base,
          sha,
          role,
          ...(role === "write" ? { branch, head: sha } : {}),
          ...(role !== "skip" ? { artifact: pinned[i].artifact } : {}),
        }));
        await bench.agent({
          answer: { status: "done", summary: "adjusted" },
          files: joint ? { "buckyos/a.txt": "app", "buckyos-websdk/b.txt": "sdk" } : { "a.txt": "app" },
        });
        const result = await run("develop", {
          ...request,
          repos,
          start: planned.cwd,
          expected: planned.runtime,
          os: "linux",
          tool: "codex",
          prompt: "repair",
        });
        assert.equal(result.directory, planned.directory);
        assert.equal(result.repos.length, 2);
        assert.equal(result.repos.filter((r: Row) => r.artifact).length, joint ? 2 : 1);
        assert.equal(result.repos[0].branch, "feature/v071/" + task);
        assert.equal(result.repos[1].role, joint ? "write" : "read");
        const prompt = (await bench.prompts()).at(-1)!;
        assert.equal(prompt.cwd, planned.directory);
        assert.ok(prompt.prompt.includes("在 AIWS 工作台准备版本和任务"));
      }
    } finally {
      await Deno.remove(bench.dir, { recursive: true });
    }
  },
});
