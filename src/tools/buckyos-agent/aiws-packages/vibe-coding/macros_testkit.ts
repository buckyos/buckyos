import { fileURLToPath } from "node:url";
import { ProgramHost } from "../../../../frame/aiworkspace/aiws/aiws.js";
import { assets, macroOps, macros } from "./src/macros.mjs";
import { sourceId, tables } from "./src/schema.mjs";

// deno-lint-ignore no-explicit-any
export type Row = Record<string, any>;
const bin = fileURLToPath(new URL("../../../../../test/aiws_vibe_coding/rehearsal/bin", import.meta.url));
const types: Record<string, RegExp> = {
  id: /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/,
  line: /^[^\u0000-\u001f]{1,256}$/,
  integer: /^\d+$/,
  git_commit: /^[0-9a-f]{40}$/,
  git_ref: /^[A-Za-z0-9_+][A-Za-z0-9._/+-]*$/,
  github_repo: /^[A-Za-z0-9-]+\/[A-Za-z0-9._-]+$/,
  time: /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/,
};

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

  constructor(public dir: string) {}

  static async start() {
    const bench = new Bench(await Deno.makeTempDir({ prefix: "vibe-" }));
    const { dir } = bench;
    await Deno.mkdir(dir + "/github/origin", { recursive: true });
    await Deno.writeTextFile(
      dir + "/gitconfig",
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
      AIWS_REHEARSAL: this.dir + "/github",
      GIT_CONFIG_GLOBAL: this.dir + "/gitconfig",
      GIT_CONFIG_NOSYSTEM: "1",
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
    }
    const git = (...argv: string[]) => sh(work, "git", "-c", "user.name=Seed", "-c", "user.email=seed@example.com", ...argv);
    await git("init", "--quiet", "--initial-branch", base);
    await git("add", "--all");
    await git("commit", "--quiet", "--message", "seed");
    const origin = this.dir + "/github/origin/" + path + ".git";
    await Deno.mkdir(origin.replace(/\/[^/]*$/, ""), { recursive: true });
    await sh(this.dir, "git", "clone", "--quiet", "--bare", work, origin);
    await this.github((state: Row) => {
      state.repos[path] = { id: "R_" + path.replace("/", "_"), default: base, permission: "WRITE", issues_on: true, last: 10, issues: [], pulls: [], runs: {}, ...more };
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
              input.fields.filter((f: Row) => row[f.name] != null).map((f: Row) => [f.field_id, options(f.field_id)?.find((o: Row) => o.option_id === row[f.name])?.label ?? row[f.name]]),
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
      targets: Object.fromEntries(Object.keys(manifest.targets ?? {}).map((alias) => [alias, this.devices[alias]])),
      trigger: { principal: "tester", ...(more.schedule ? { schedule: "w1" } : {}) },
      release: { version: 1 },
    });
    const host = new ProgramHost(root);
    const counts: Record<string, number> = {};
    // deno-lint-ignore no-explicit-any
    (globalThis as any).__aiwsBridge = async (op: string, req: Row) => {
      const target = (alias: string) => manifest.targets[alias];
      const file = (alias: string, name: string) => this.root(alias) + "/" + target(alias).files[name].replaceAll("{run_id}", run_id);
      const bytes = async (path: string) => ({ size: (await Deno.stat(path)).size, digest: "" });
      if (op === "runtime.write") {
        const path = file(req.target, req.file);
        await Deno.mkdir(path.replace(/\/[^/]*$/, ""), { recursive: true });
        await Deno.writeTextFile(path, req.text);
        return bytes(path);
      }
      if (op === "runtime.read") return { text: await Deno.readTextFile(file(req.target, req.file)) };
      if (op === "runtime.copy") {
        const to = file(req.to.target, req.to.file);
        await Deno.mkdir(to.replace(/\/[^/]*$/, ""), { recursive: true });
        await Deno.copyFile(file(req.from.target, req.from.file), to);
        return bytes(to);
      }
      const { target: alias, action, params: given } = req;
      const spec = target(alias).actions[action];
      const id = alias + "." + action;
      counts[id] = (counts[id] ?? 0) + 1;
      if (counts[id] > (spec.max_calls ?? 1)) throw Error(id + " called more than " + (spec.max_calls ?? 1) + " times");
      const wanted = Object.keys(spec.params ?? {}).sort().join();
      if (Object.keys(given).sort().join() !== wanted) throw Error(id + " takes " + wanted + ", got " + Object.keys(given));
      for (const [name, type] of Object.entries(spec.params ?? {}) as [string, Row | string][]) {
        const ok = typeof type === "string" ? types[type].test(String(given[name])) : type.values.includes(given[name]);
        if (!ok) throw Error(id + ": " + name + " = " + JSON.stringify(given[name]) + " is refused");
      }
      const fill = (text: string) =>
        text.replace(/\{(file:)?([a-z][a-z0-9_]*)\}/g, (_all, isFile, name) => isFile ? file(alias, name) : name === "run_id" ? run_id : String(given[name]));
      const cwd = this.root(alias) + "/" + fill(spec.cwd ?? "");
      await Deno.mkdir(this.root(alias) + "/runs/" + run_id, { recursive: true });
      const argv = spec.argv.map(fill);
      const env = Object.fromEntries(Object.entries(spec.env ?? {}).map(([k, v]) => [k, fill(v as string)]));
      const child = new Deno.Command(argv[0], { args: argv.slice(1), cwd, clearEnv: true, env: { ...this.env, ...env }, stdin: "piped", stdout: "piped", stderr: "piped" }).spawn();
      const input = child.stdin.getWriter();
      if (spec.stdin) await input.write(await Deno.readFile(file(alias, spec.stdin))).catch(() => {});
      await input.close().catch(() => {});
      const r = await child.output();
      this.calls.push({ alias, action, params: given, exit: r.code });
      return { exit_code: r.code, stdout: spec.quiet ? "" : new TextDecoder().decode(r.stdout), stderr: spec.quiet ? "" : new TextDecoder().decode(r.stderr) };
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
          (tables[name as keyof typeof tables].fields as Row[]).filter((f) => f.default).map((f) => [f.name, f.options?.find((o: Row) => o.option_id === f.default)?.label ?? f.default]),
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
