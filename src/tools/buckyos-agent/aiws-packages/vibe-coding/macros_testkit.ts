import { createHash } from "node:crypto";
import { userInfo } from "node:os";
import { fileURLToPath } from "node:url";
import { ProgramHost } from "../../../../frame/aiworkspace/aiws/aiws.js";
import { assets, macroOps, macros } from "./src/macros.mjs";
import { sourceId, tables } from "./src/schema.mjs";

// deno-lint-ignore no-explicit-any
export type Row = Record<string, any>;
const bin = fileURLToPath(new URL("../../../../../test/aiws_vibe_coding/rehearsal/bin", import.meta.url));
const jobFile = Deno.env.get("AIWS_JOB_FILE") || fileURLToPath(new URL("../../../../../../buckyos-websdk/cli/runtime/aiws_job.ts", import.meta.url));
const platform = Deno.build.os === "darwin" ? "macos" : Deno.build.os;

export async function sh(cwd: string, ...argv: string[]) {
  const r = await new Deno.Command(argv[0], { args: argv.slice(1), cwd, stdout: "piped", stderr: "piped" }).output();
  const text = new TextDecoder().decode(r.stdout).trim();
  if (!r.success) throw Error(argv.join(" ") + "\n" + text + new TextDecoder().decode(r.stderr));
  return text;
}

export class Bench {
  tables: Record<string, Row[]> = Object.fromEntries(Object.keys(tables).map((name) => [name, []]));
  docs: Record<string, string> = {};
  notes: Record<string, Row> = {};
  calls: { alias: string; action: string; params: Row; exit: number | null }[] = [];
  devices: Row = {
    github: { name: "OOD1", os: "linux" },
    dev: { name: "工作机", os: "linux" },
    dv: { name: "DV", os: "linux" },
    box: { name: "Box", os: "linux" },
  };
  seq = 0;
  checkouts: Record<string, string> = {};

  constructor(public dir: string) {}

  static async start() {
    const bench = new Bench(await Deno.makeTempDir({ prefix: "vibe-" }));
    const { dir } = bench;
    await Deno.mkdir(dir + "/github/origin", { recursive: true });
    await Deno.symlink(dir + "/github", dir + "/.aiws-rehearsal");
    await Deno.writeTextFile(
      dir + "/.gitconfig",
      '[user]\nname = Bench\nemail = bench@example.com\n[url "' + dir + '/github/origin/"]\ninsteadOf = https://github.com/\n[init]\ndefaultBranch = main\n',
    );
    await bench.github({ login: "bench-bot", repos: {}, faults: [] });
    return bench;
  }

  get env() {
    return {
      PATH: bin + ":" + Deno.env.get("PATH"),
      HOME: this.dir,
      LANG: "C.UTF-8",
      AIWS_WORKSPACES: "bench",
      AIWS_REPOS: "acme/workbench-app,acme/workbench-sdk",
    };
  }

  // deno-lint-ignore no-explicit-any
  async github(change?: any): Promise<any> {
    const path = this.dir + "/github/github.json";
    if (typeof change === "function") {
      const state = JSON.parse(await Deno.readTextFile(path));
      change(state);
      await Deno.writeTextFile(path, JSON.stringify(state));
    } else if (change) await Deno.writeTextFile(path, JSON.stringify(change));
    return JSON.parse(await Deno.readTextFile(path));
  }

  async repo(path: string, base: string, files: Record<string, string>, more: Row = {}) {
    const work = this.dir + "/seed/" + path;
    await Deno.mkdir(work, { recursive: true });
    for (const [name, text] of Object.entries(files)) {
      await Deno.mkdir((work + "/" + name).replace(/\/[^/]*$/, ""), { recursive: true });
      await Deno.writeTextFile(work + "/" + name, text);
      if (name === ".aiws/prepare") await Deno.chmod(work + "/" + name, 0o755);
    }
    const git = (...argv: string[]) => sh(work, "git", "-c", "user.name=Seed", "-c", "user.email=seed@example.com", ...argv);
    await git("init", "--quiet", "--initial-branch", base);
    await git("add", "--all");
    await git("commit", "--quiet", "--message", "seed");
    const origin = this.dir + "/github/origin/" + path + ".git";
    await Deno.mkdir(origin.replace(/\/[^/]*$/, ""), { recursive: true });
    await sh(this.dir, "git", "clone", "--quiet", "--bare", work, origin);
    await this.github((state: Row) => {
      state.repos[path] = {
        id: "R_" + path.replace("/", "_"),
        default: base,
        permission: "WRITE",
        issues_on: true,
        last: 10,
        issues: [],
        pulls: [],
        runs: {},
        ...more,
      };
    });
  }

  async agent(...steps: Row[]) {
    await Deno.writeTextFile(this.dir + "/github/agent.json", JSON.stringify(steps));
  }

  async prompts() {
    const text = await Deno.readTextFile(this.dir + "/github/agent.log").catch(() => "");
    return text.trim().split("\n").filter(Boolean).map((line) => JSON.parse(line) as Row);
  }

  find(name: string, where: Row) {
    return this.tables[name].find((row) => Object.entries(where).every(([k, v]) => row[k] === v))!;
  }

  root(alias: string) {
    return this.dir + "/" + this.devices[alias].name;
  }

  async job(alias: string, request: Row, started?: (child: Deno.ChildProcess) => Promise<void>) {
    const device = this.devices[alias];
    if (request.args.os && request.args.os !== device.os) throw Error("unsupported platform in fixture");
    const cwd = this.root(alias);
    await Deno.mkdir(cwd, { recursive: true });
    const sharedCoding = device.node && alias !== "github";
    const isolated = !device.node && alias !== "github";
    const binding = {
      ...(device.node
        ? { runtime_id: "host", node_did: device.node, profile_id: "aiws-ws-" + (sharedCoding ? "1" : "0").repeat(32) }
        : { runtime_id: "rt_" + alias, executor_id: "exec-" + alias, profile_id: "vibe-" + alias }),
      name: device.name,
      os: platform,
      account: userInfo().username,
      repos: this.env.AIWS_REPOS.split(","),
      isolated,
    };
    const input = {
      identity: "did:bns:bench",
      workspace_id: "bench",
      binding,
      ...request,
      args: { ...request.args, ...(request.args.os ? { os: platform } : {}) },
    };
    const child = new Deno.Command(Deno.execPath(), {
      args: ["run", "--allow-read", "--allow-write", "--allow-env", "--allow-run", "--allow-sys", jobFile],
      cwd,
      env: { ...this.env, AIWS_ISOLATED: isolated ? "1" : "0", ...(sharedCoding ? { AIWS_JOB_KIND: "coding" } : {}) },
      clearEnv: true,
      stdin: "piped",
      stdout: "piped",
      stderr: "piped",
    }).spawn();
    const writer = child.stdin.getWriter();
    await writer.write(new TextEncoder().encode(JSON.stringify(input)));
    await writer.close();
    const [response] = await Promise.all([child.output(), started?.(child)]);
    if (!response.success) throw Error(new TextDecoder().decode(response.stderr));
    return JSON.parse(new TextDecoder().decode(response.stdout));
  }

  async external(alias: string, request: Row) {
    const deviceAlias = alias === "publish" ? "dev" : alias === "proposal" ? "github" : alias;
    const device = this.devices[deviceAlias];
    const cwd = this.root(deviceAlias);
    await Deno.mkdir(cwd, { recursive: true });
    const config = cwd + "/vibe.json";
    const repos = Object.fromEntries(this.env.AIWS_REPOS.split(",").map((name) => [
      name,
      { checkout: this.checkouts[name] ?? this.dir + "/github/origin/" + name + ".git", base: name.endsWith("-sdk") ? "dev" : "main" },
    ]));
    await Deno.writeTextFile(config, JSON.stringify({
      account: userInfo().username, workspace_id: "bench", runtime_id: device.node ? "host" : "rt_" + alias,
      name: device.name, isolated: true, repos,
      actions: ["project.preview", "project.sync", "project.analyze", "project.plan", "project.develop", "project.inspect",
        "project.handoff", "project.reclaim", "prepare", "worktree", "develop", "analyze", "verify", "review", "push", "propose", "test"],
    }));
    if (request.args.os) {
      if (request.args.os !== device.os) throw Error("unsupported platform in fixture");
      request = { ...request, args: { ...request.args, os: platform } };
    }
    const response = await new Deno.Command(Deno.execPath(), {
      args: ["run", "--allow-read", "--allow-write", "--allow-env", "--allow-run", "--allow-sys", jobFile.replace("aiws_job.ts", "vibe.ts"), alias, config, JSON.stringify(request)],
      cwd, env: this.env, clearEnv: true,
      stdin: "null", stdout: "piped", stderr: "piped",
    }).output();
    const decoder = new TextDecoder();
    return {
      state: "exited", exit_code: response.code, stdout: decoder.decode(response.stdout), stderr: decoder.decode(response.stderr),
      stdout_truncated: false, stderr_truncated: false, truncated: false, op_id: request.run_id + ".external", store_id: alias, duration_ms: 0,
    };
  }

  async run(key: keyof typeof macros, params: Row = {}, more: Row = {}) {
    const { payload } = macroOps(key, "macros-content", "a");
    const { manifest } = payload.program;
    const run_id = "run" + ++this.seq;
    const root = this.dir + "/" + run_id;
    const put = async (path: string, value: unknown) => {
      await Deno.mkdir((root + "/" + path).replace(/\/[^/]*$/, ""), { recursive: true });
      await Deno.writeTextFile(root + "/" + path, typeof value === "string" ? value : JSON.stringify(value));
    };
    const inputs: Row = {};
    for (const [name, input] of Object.entries(manifest.inputs) as [string, Row][]) {
      inputs[name] = { entity_id: input.entity_id, type_id: input.type_id };
      const at = "context/entities/" + input.entity_id + "/";
      if (input.type_id === "buckyos.container") {
        const members = name === "docs"
          ? Object.entries(this.docs).map(([entity_id, text]) => ({ entity_id, type_id: "buckyos.richtext", text }))
          : Object.entries(this.notes).map(([entity_id, data]) => ({ entity_id, type_id: "buckyos.annotation", data }));
        for (const member of members) {
          const dir = "context/entities/" + member.entity_id + "/";
          if ("text" in member) await put(dir + "content.md", member.text);
          else await put(dir + "content.json", member.data);
          await put(dir + "meta.json", {});
        }
        await put(at + "meta.json", { members: members.map(({ entity_id, type_id }) => ({ entity_id, type_id })) });
        continue;
      }
      const options = (id: string) => (tables[name as keyof typeof tables].fields as Row[]).find((f) => f.field_id === id)?.options;
      await put(at + "schema.json", { fields: input.fields });
      await put(
        at + "rows.jsonl",
        this.tables[name].map((row) =>
          JSON.stringify({
            id: row._id,
            v: Object.fromEntries(
              input.fields.filter((f: Row) => row[f.name] != null).map((f: Row) => [
                f.field_id,
                options(f.field_id)?.find((o: Row) => o.option_id === row[f.name])?.label ?? row[f.name],
              ]),
            ),
          })
        ).join("\n"),
      );
    }
    const values = { ...params };
    for (const [name, spec] of Object.entries(manifest.params ?? {}) as [string, Row][]) {
      if (values[name] !== undefined) continue;
      if (spec.from) {
        const [record, field] = spec.from.split(".");
        const table = manifest.params[record].input;
        values[name] = this.tables[table].find((row) => row._id === values[record])?.[field];
      } else if (spec.default !== undefined) values[name] = spec.default;
      if (values[name] === undefined && !spec.optional) throw Error("missing parameter " + name);
    }
    const now = new Date(Date.now()).toISOString();
    await put("context/inputs.json", inputs);
    await put("request.json", {
      run_id,
      now,
      today: now.slice(0, 10),
      params: values,
      trigger: { principal: "tester", ...(more.schedule ? { schedule: "w1" } : {}) },
      release: { version: 1 },
    });
    const host = new ProgramHost(root);
    const counts: Record<string, number> = {};
    // deno-lint-ignore no-explicit-any
    (globalThis as any).__aiwsBridge = async (op: string, req: Row) => {
      if (op !== "buckyos.command") throw Error("Unexpected operation: " + op);
      const { resource: alias, id, args, version } = req;
      const spec = manifest.commands.find((one: Row) => one.id === id && one.resource === alias && one.version === version);
      const key = id + "/" + alias;
      counts[key] = (counts[key] ?? 0) + 1;
      if (!spec || counts[key] > spec.max_calls) throw Error(id + " refused by declaration");
      if (id === "external.run") {
        const result = await this.external(alias, args.request);
        this.calls.push({ alias, action: args.request.action, params: args.request.args, exit: result.exit_code });
        return { result };
      }
      if (id === "file.copy") {
        const source = this.root("github") + "/artifacts/" + args.sha256;
        const file = await Deno.readFile(source);
        const sha256 = createHash("sha256").update(file).digest("hex");
        if (args.sha256 !== sha256 || alias !== "candidate") throw Error("invalid candidate transfer");
        const dir = this.root("box") + "/artifacts";
        await Deno.mkdir(dir, { recursive: true });
        await Deno.writeFile(dir + "/" + args.sha256, file);
        this.calls.push({ alias, action: "copy", params: args, exit: 0 });
        return { result: { sha256, size: file.length, bytes_copied: file.length, state: "completed", ...more.copyReceipt } };
      }
      const reply = await this.job(alias, {
        id,
        version,
        args,
        run_id,
        operation_id: run_id + "-" + id + "-" + counts[key],
        trigger: more.schedule ? "schedule" : "manual",
      });
      this.calls.push({ alias, action: id.split(".")[1], params: args, exit: reply.ok ? 0 : 1 });
      if (!reply.ok) return { error: reply.error.message, code: reply.error.code };
      return { result: reply.result };
    };
    const source = assets.find((a) => a.placeholder === payload.program.source)!;
    const code = await import("data:text/javascript;base64," + source.base64);
    await code.default(host.aiws);
    for (const [name, spec] of Object.entries(manifest.results) as [string, Row][]) {
      const got = host.results.find((r: Row) => r.name === name);
      if (!got) throw Error(key + " did not write result " + name);
      const allowed = spec.fields.map((f: Row) => f.name);
      for (const field of got.fields) if (!allowed.includes(field)) throw Error(key + "." + name + " writes undeclared " + field);
      this.apply(name, got.rows, got.key);
    }
    if (host.results.length !== Object.keys(manifest.results).length) throw Error(key + " wrote an undeclared result");
  }

  apply(name: string, rows: Row[], key: string[] = []) {
    const known = new Set(tables[name as keyof typeof tables].fields.map((f) => f.name));
    for (const row of rows) {
      for (const field of Object.keys(row)) if (field !== "_id" && !known.has(field)) throw Error(name + " has no field " + field);
      for (const { name: label, options } of tables[name as keyof typeof tables].fields as Row[]) {
        if (options && row[label] && !options.some((o: Row) => o.label === row[label])) throw Error(name + "." + label + " has no option " + row[label]);
      }
      const old = this.tables[name].find((r) => row._id ? r._id === row._id : key.every((k) => r[k] === row[k]));
      const now = JSON.parse(JSON.stringify(row));
      if (old) Object.assign(old, now);
      else {
        const defaults = Object.fromEntries(
          (tables[name as keyof typeof tables].fields as Row[]).filter((f) => f.default).map((
            f,
          ) => [f.name, f.options?.find((o: Row) => o.option_id === f.default)?.label ?? f.default]),
        );
        this.tables[name].push({ _id: name + (this.tables[name].length + 1), ...defaults, ...now });
      }
    }
  }

  async close() {
    await Deno.remove(this.dir, { recursive: true });
  }
}

export const inputId = sourceId;
