import assert from "node:assert/strict";
import { userInfo } from "node:os";
import { fileURLToPath } from "node:url";
import { Bench, type Row, sh } from "../../src/tools/buckyos-agent/aiws-packages/vibe-coding/macros_testkit.ts";

const app = "acme/workbench-app";
const sdk = "acme/workbench-sdk";
const id = "aiws-20261228-012abc";
const base = "version/" + id;

async function files(root: URL, prefix = "", result: Record<string, string> = {}) {
  for await (const entry of Deno.readDir(new URL(prefix, root))) {
    const path = prefix + entry.name;
    if (entry.isDirectory) await files(root, path + "/", result);
    else if (entry.isFile) result[path] = await Deno.readTextFile(new URL(path, root));
  }
  return result;
}

Deno.test({
  name: "0.1.23 test version adds an isolated product branch, reuses it and verifies one- and two-repository tasks",
  ignore: Deno.build.os !== "linux" || userInfo().uid === 0,
  async fn() {
    const bench = await Bench.start();
    try {
      await Deno.writeTextFile(bench.dir + "/.gitconfig", '[protocol]\nallow = never\n[protocol "file"]\nallow = always\n', {
        append: true,
      });
      const config = bench.dir + "/config.json";
      await Deno.writeTextFile(
        config,
        JSON.stringify({
          github: {
            org: "acme",
            repos: { app: { name: "workbench-app", base: "main" }, sdk: { name: "workbench-sdk", base: "develop" } },
            allow: [app, sdk],
            reviewer_config_dir: bench.dir,
          },
          devices: {},
        }),
      );
      await bench.repo(app, "main", await files(new URL("repos/workbench-app/", import.meta.url)));
      await bench.repo(sdk, "develop", await files(new URL("repos/workbench-sdk/", import.meta.url)));
      const head = (repo: string, branch: string) =>
        sh(bench.dir + "/github/origin/" + repo + ".git", "git", "rev-parse", "--verify", "refs/heads/" + branch);
      const originals = await Promise.all([head(app, "main"), head(sdk, "develop")]);
      const setup = async (...flags: string[]) => {
        const proc = await new Deno.Command("node", {
          args: [fileURLToPath(new URL("project-fixture.mjs", import.meta.url)), "--config", config, "--run", id, ...flags],
          env: { ...bench.env, GIT_ALLOW_PROTOCOL: "file" },
          clearEnv: true,
        }).output();
        assert(proc.success, new TextDecoder().decode(proc.stderr));
      };
      await setup();
      await assert.rejects(() => head(app, base));
      await setup("--write");
      const entry = await head(app, base);
      await setup("--write");
      assert.equal(await head(app, base), entry);
      assert.deepEqual(await Promise.all([head(app, "main"), head(sdk, "develop")]), originals);
      const job = async (name: string, args: Row) => {
        const alias = name.startsWith("github.") ? "github" : name === "coding.verify" ? "dv" : "dev";
        const response = await bench.job(alias, {
          id: name,
          version: 1,
          trigger: "manual",
          run_id: id,
          operation_id: crypto.randomUUID(),
          args,
        });
        if (!response.ok) throw Error(response.error.message);
        return response.result;
      };
      const transfer = async (from: string, to: string, artifact: Row) => {
        await Deno.mkdir(bench.root(to) + "/artifacts", { recursive: true });
        const path = "/artifacts/" + artifact.id;
        await Deno.copyFile(bench.root(from) + path, bench.root(to) + path);
      };
      const bundle = async (repo: string, branches: Row[] = [], to = "dev") => {
        const branch = repo === app ? base : "develop";
        const source = await job("github.bundle", { repo, base: branch, branches });
        await transfer("github", to, source.artifact);
        return { ...source, repo, base: branch, name: repo === app ? "app" : "sdk" };
      };
      const product = await bundle(app);
      const run = (mode: string, args: Row) => job("coding.project", { version: id, primary: "app", entry, mode, ...args });
      assert.equal((await run("preview", { repos: [product], entry: undefined })).approval, entry);
      const preview = await run("preview", { repos: [product] });
      assert.deepEqual(preview.repos.map((r: Row) => [r.name, r.repo, r.base]), [["app", app, base], ["sdk", sdk, "develop"]]);
      const pinned = [{ ...product, role: "write" }, { ...await bundle(sdk), role: "read" }];
      const synced = await run("sync", { start: ".", repos: pinned });
      assert.equal(synced.cwd, ".");
      const alone = { task: "sdk-fix", worktree: "sdk-fix-id", description: "SDK only" };
      const sdkOnly = await run("plan", {
        ...alone,
        repos: [{ ...product, role: "skip" }, { ...pinned[1], role: "write", artifact: undefined }],
      });
      assert.equal(sdkOnly.cwd, "sdk");
      assert.deepEqual(sdkOnly.repos.map((r: Row) => r.role), ["skip", "write"]);
      await assert.rejects(() =>
        run("plan", { ...alone, repos: [{ ...product, role: "write" }, { ...pinned[1], role: "skip", artifact: undefined }] })
      );
      for (const joint of [false, true]) {
        const task = joint ? "sdk-joint" : "header-fix";
        const info = { task, worktree: task + "-id", description: JSON.stringify({ title: task, prompt: "verify", checks: [] }) };
        const request = pinned.map(({ artifact, ...r }, i) => ({ ...r, role: joint ? "write" : r.role, ...(i === 0 ? { artifact } : {}) }));
        const plan = await run("plan", { ...info, repos: request });
        assert.equal(plan.cwd, joint ? "." : "app");
        const expected = joint ? ["write", "write"] : ["write", "read"];
        assert.deepEqual(plan.repos.map((r: Row) => r.role), expected);
        const repos = plan.repos.map(({ name, repo, base, sha, role, branch }: Row, i: number) => ({
          name,
          repo,
          base,
          sha,
          role,
          artifact: pinned[i].artifact,
          ...(branch ? { branch, head: sha } : {}),
        }));
        for (const r of repos.filter((r: Row) => r.role === "write")) {
          await job("github.prepare", { repo: r.repo, base: r.base, branch: r.branch, sha: r.sha, key: info.worktree });
        }
        await bench.agent({
          answer: { status: "done", summary: "verify fixture" },
          files: joint ? { "app/API_VERSION": "2\n", "sdk/API_VERSION": "2\n" } : { "header-note.md": "sample\n" },
        });
        const done = await run("develop", {
          ...info,
          repos,
          start: plan.cwd,
          expected: plan.runtime,
          tool: "codex",
          os: "linux",
          prompt: task,
        });
        assert.equal(done.repos.filter((r: Row) => r.artifact).length, joint ? 2 : 1);
        const verify = [];
        for (const r of done.repos) {
          const branches = [];
          if (r.artifact) {
            assert.equal(r.verified, true);
            await transfer("dev", "github", r.artifact);
            const acceptance = await job("github.accept", {
              project: true,
              repo: r.repo,
              branch: r.branch,
              old: r.sha,
              head: r.head,
              artifact: r.artifact,
            });
            assert.equal(acceptance.head, r.head);
            branches.push({ branch: r.branch, head: r.head });
          }
          verify.push({ ...await bundle(r.repo, branches, "dv"), branches });
        }
        const checked = await job("coding.verify", { primary: "app", repos: verify });
        assert.equal(checked.status, "passed", checked.report);
        assert.ok(checked.report.includes("work together on interface " + (joint ? "2" : "1")));
      }
    } finally {
      await Deno.remove(bench.dir, { recursive: true });
    }
  },
});
