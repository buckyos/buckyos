import { cp } from "node:fs/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import { resolve } from "node:path";

const at = (path: string) => new URL(path, import.meta.url);
const [mode, directory, ...rest] = Deno.args;
const refresh = mode === "--refresh";
if (rest.length || !(refresh ? !directory : ["--direct", "--console"].includes(mode) && directory)) {
  throw Error("Use make.ts --refresh to rebuild the preinstalled console beside this file, make.ts --console <new directory> to stage it elsewhere, or make.ts --direct <new directory> to stage the 0.1.x workbench of src/.");
}
const console_ = mode !== "--direct";
const { workspace } = await import(console_ ? "./console/seed.mjs" : "./src/seed.mjs");
const scratch = refresh ? await Deno.makeTempDir({ prefix: "vibe-coding-" }) : "";
const destination = resolve(refresh ? scratch + "/vibe-coding" : directory);
const output = (name: string) => new URL(name, pathToFileURL(destination + "/"));
const app = JSON.parse(await Deno.readTextFile(at(console_ ? "console/app.json" : "legacy/app.json")));
const template = {
  id: app.name,
  title: app.show_name,
  description: console_
    ? "用普通的表格、按钮和画布管理版本、任务和执行记录。每个块都可以改、可以换。设备和 GitHub 由主人单独批准。"
    : "使用开发机上的本地仓库和已批准的项目工具。GitHub、交付和跨机复制单独授权。",
  category: "workspace",
  meta: { topic: "development" },
};
const host = "127.0.0.1";
const listeners = Array.from({ length: 3 }, () => Deno.listen({ hostname: host, port: 0 }));
const [apiPort, nfsPort, llmPort] = listeners.map((l) => String(l.addr.port));
for (const listener of listeners) listener.close();
const api = "http://" + host + ":" + apiPort + "/kapi/aiworkspace";
const nfs = "http://" + host + ":" + nfsPort;
let seq = 0;
async function rpc(method: string, params: Record<string, unknown>) {
  const res = await fetch(api, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ method, params, sys: [++seq, "tok-alice"] }),
  });
  const { error, result } = await res.json();
  if (!res.ok || error || result?.ok === false || ["conflict", "rejected"].includes(result?.status)) {
    throw Error(method + " " + (params.message ?? "") + " " + JSON.stringify(error || result));
  }
  return result;
}

async function create() {
  const { workspace_id, epoch } = await rpc("ws.create", { title: template.title });
  let source = JSON.stringify(workspace.commits);
  const bucket_id = "user/aiworkspace/alice/assets";
  for (const [i, asset] of workspace.assets.entries()) {
    const key = "vibe-coding/program-" + i;
    const res = await fetch(nfs + "/bucket/v1/" + bucket_id + "/" + key, {
      method: "PUT",
      body: Uint8Array.fromBase64(asset.base64),
    });
    if (!res.ok) throw Error(await res.text());
    await res.body?.cancel();
    const { object_id } = await rpc("asset.import_object", { workspace_id, bucket_id, key });
    source = source.replaceAll(asset.placeholder, object_id);
  }
  for (const control of workspace.controls) {
    const files = Object.entries(control.files).map(([name, file]) => ({
      name,
      base64: new TextEncoder().encode(typeof file === "string" ? file : JSON.stringify(file)).toBase64(),
    }));
    const result = await rpc("ext.build", { workspace_id, files, id_seed: template.id });
    if (!result.def_entity_id) throw Error(JSON.stringify(result));
    source = source.replaceAll(control.placeholder, result.def_entity_id);
  }
  const surfaces: string[] = [];
  for (const { message, operations } of JSON.parse(source)) {
    for (const op of operations) if (op.payload?.kind === "surface") surfaces.push(op.entity_id);
    await rpc("doc.commit", {
      protocol_version: "1.3",
      workspace_id,
      epoch,
      idempotency_key: crypto.randomUUID(),
      message,
      operations,
    });
  }
  const result = await rpc("ext.export_template", { workspace_id, surfaces, data: console_ ? ["records", "macros"] : ["req-docs"], template });
  const bundle = console_
    ? { manifest: { host_api: {}, controls: [] }, files: [] }
    : await rpc("ext.export", { workspace_id, entity_ids: result.controls, purpose: "package" });
  const { host_api, controls } = bundle.manifest;
  if (controls.length !== workspace.controls.length || !console_ && host_api.html !== 8) {
    throw Error("Incomplete template export");
  }
  const manifest = {
    manifest_version: 7,
    purpose: "aiws",
    host_api,
    controls,
    workspace_templates: [result.template],
  };
  const files = new Map<string, Uint8Array>();
  for (const f of result.files) files.set(f.path, Uint8Array.fromBase64(f.base64));
  for (const file of bundle.files) {
    let bytes: Uint8Array;
    if (file.text != null) bytes = new TextEncoder().encode(file.text);
    else {
      const res = await fetch(api + "/asset/" + workspace_id + "/" + encodeURIComponent(file.obj_id), {
        headers: { authorization: "Bearer tok-alice" },
      });
      if (!res.ok) throw Error(file.path + " " + res.status);
      bytes = await res.bytes();
    }
    if (!file.path.startsWith("controls/") || files.has(file.path) || bytes.length !== file.size) {
      throw Error(file.path);
    }
    files.set(file.path, bytes);
  }
  return { manifest, files };
}

async function write({ manifest, files }: Awaited<ReturnType<typeof create>>) {
  if (!console_ && JSON.stringify(JSON.parse(await Deno.readTextFile(at("legacy/aiws-manifest.json")))) !== JSON.stringify(manifest)) {
    const [major, minor, patch] = app.version.split(".").map(Number);
    app.version = [major, minor, patch + 1].join(".");
  }
  const stage = await Deno.makeTempDir({ dir: resolve(destination, ".."), prefix: ".export-" });
  try {
    for (const [name, bytes] of files) {
      if (
        !/^(templates|controls)\//.test(name) ||
        name.split("/").some((part) => !part || /^\.{1,2}$|[%?#\\]/.test(part))
      ) {
        throw Error(name);
      }
      await Deno.mkdir(stage + "/" + name.slice(0, name.lastIndexOf("/")), { recursive: true });
      await Deno.writeFile(stage + "/" + name, bytes);
    }
    for (const [name, data] of [["aiws-manifest.json", manifest], ["app.json", app]]) {
      await Deno.writeTextFile(stage + "/" + name, JSON.stringify(data, null, 2) + "\n");
    }
    await Deno.mkdir(destination);
    for (const name of ["templates", ...(manifest.controls.length ? ["controls"] : []), "aiws-manifest.json", "app.json"]) {
      await Deno.rename(stage + "/" + name, output(name));
    }
    console.log(app.name, app.version, files.size, manifest.workspace_templates[0].digest, destination);
  } finally {
    await Deno.remove(stage, { recursive: true });
  }
}

const PACKAGE = ["app.json", "aiws-manifest.json", "templates", "controls"];

/** The staged console in place of the package beside this file: all of it, or nothing. */
async function replace() {
  const held = (await Deno.readTextFile(at("app.json")).catch(() => null)) && {
    app: JSON.parse(await Deno.readTextFile(at("app.json"))),
    manifest: JSON.parse(await Deno.readTextFile(at("aiws-manifest.json"))),
  };
  const manifest = JSON.parse(await Deno.readTextFile(output("aiws-manifest.json")));
  // the same checks as when the product is built
  const { success, stderr } = await new Deno.Command("python3", {
    args: ["-B", "-c", "import sys; from pathlib import Path; from finish_agent_tools_copy import _bundle; _bundle(Path(sys.argv[1]))", destination],
    cwd: at("../../../"),
  }).output();
  if (!success) throw Error(new TextDecoder().decode(stderr));
  if (manifest.controls.length || manifest.workspace_templates[0].requires?.controls?.length) throw Error("The console takes no custom controls");
  if (held && JSON.stringify(held.manifest) !== JSON.stringify(manifest)) {
    const [was, now] = [held.app, app].map((one) => one.version.split(".").map(Number));
    const newer = now.findIndex((n: number, i: number) => n !== was[i]);
    if (newer < 0 || now[newer] < was[newer]) throw Error("The preinstalled package is " + held.app.version + " with other content. Raise the version in console/app.json: a version never changes what it holds.");
  }
  for (const name of PACKAGE) await Deno.remove(at(name), { recursive: true }).catch((error) => { if (!(error instanceof Deno.errors.NotFound)) throw error; });
  for await (const { name } of Deno.readDir(destination)) await cp(output(name), at(name), { recursive: true });
  console.log("The preinstalled package is now " + app.version);
}

const backend = new Deno.Command("node", {
  args: [fileURLToPath(at("../../../../frame/desktop/tests/aiworkspace/start-backend.mjs"))],
  clearEnv: true,
  env: {
    PATH: Deno.env.get("PATH")!,
    AIWS_BIN: Deno.env.get("AIWS_BIN") || fileURLToPath(at("../../../../target/debug/aiworkspace")),
    NFS_BIN: Deno.env.get("NFS_BIN") || fileURLToPath(at("../../../../target/debug/nfs_server")),
    AIWS_E2E_BACKEND_PORT: apiPort,
    AIWS_E2E_NDM_PORT: nfsPort,
    AIWS_E2E_LLM_PORT: llmPort,
    AIWS_MEDIA_PORT: "off",
  },
  stdout: "null",
}).spawn();
async function stopBackend() {
  try {
    backend.kill("SIGTERM");
  } catch (error) {
    if (!(error instanceof Deno.errors.BadResource)) throw error;
  }
  await backend.status;
}
try {
  const deadline = Date.now() + 30000;
  for (const url of [api + "/healthz", nfs + "/"]) {
    while (true) {
      const res = await fetch(url, { signal: AbortSignal.timeout(1500) }).catch(() => null);
      if (res) {
        await res.body?.cancel();
        if (res.ok || (url === nfs + "/" && res.status === 404)) break;
      }
      if (Date.now() > deadline) throw Error("Timed out waiting for " + url);
      await new Promise((r) => setTimeout(r, 100));
    }
  }
  await write(await create());
  if (refresh) await replace();
} finally {
  await stopBackend();
  if (refresh) await Deno.remove(scratch, { recursive: true });
}
