import { fileURLToPath } from "node:url";
import { workspace } from "./src/seed.mjs";

const at = (path: string) => new URL(path, import.meta.url);
const app = JSON.parse(await Deno.readTextFile(at("app.json")));
const template = {
  id: app.name,
  title: app.show_name,
  description:
    "把便签和 GitHub Issue 整理成需求，拆给多个仓库的开发机执行，联合验证后由人验收，再创建主 Issue 和 PR。需要工作区主人先授权命令和资源。",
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
  const result = await rpc("ext.export_template", { workspace_id, surfaces, template });
  const bundle = await rpc("ext.export", { workspace_id, entity_ids: result.controls, purpose: "package" });
  const { host_api, controls } = bundle.manifest;
  if (host_api.html !== 8 || controls.length !== workspace.controls.length) {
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
  const previous = await Deno.readTextFile(at("aiws-manifest.json")).catch((error) => {
    if (error instanceof Deno.errors.NotFound) return null;
    throw error;
  });
  if (previous && JSON.stringify(JSON.parse(previous)) !== JSON.stringify(manifest)) {
    const [major, minor, patch] = app.version.split(".").map(Number);
    app.version = [major, minor, patch + 1].join(".");
  }
  const stage = await Deno.makeTempDir({ dir: fileURLToPath(at(".")), prefix: ".export-" });
  const moved: string[] = [], saved: string[] = [];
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
    for (const name of ["templates", "controls", "aiws-manifest.json", "app.json"]) {
      try {
        await Deno.rename(at(name), stage + "/old-" + name);
        saved.push(name);
      } catch (error) {
        if (!(error instanceof Deno.errors.NotFound)) throw error;
      }
      await Deno.rename(stage + "/" + name, at(name));
      moved.push(name);
    }
    console.log(app.name, app.version, files.size, manifest.workspace_templates[0].digest);
  } catch (error) {
    for (const name of moved) await Deno.rename(at(name), stage + "/" + name);
    for (const name of saved) await Deno.rename(stage + "/old-" + name, at(name));
    throw error;
  } finally {
    await Deno.remove(stage, { recursive: true });
  }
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
} finally {
  await stopBackend();
}
