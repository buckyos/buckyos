// The source of the `paper` package (category `paper`: src/frame/aiworkspace/schemas/paper-template.md): its two templates are defined here, built as flow canvases in a standalone
// aiworkspace (one Workspace each, so both use the same short Block ids) and exported with `ext.export_template`
// into aiws-manifest.json and templates/<id>/ beside this file. Change a layout here, run it again and commit what it
// writes; when a template changed it raises the patch version in app.json (a library refuses other content at a
// version it holds). The build packs this folder as aiws-packages/paper-<version>.pikg (src/tools/finish_agent_tools_copy.py).
//
//   deno run -A make.ts [--bin <aiworkspace>]    the binary: --bin, $AIWS_BIN, else src/target/debug/aiworkspace
//
// A Block is one rich text whose single paragraph or heading has the Block's id as its block id: the Agent fills it
// with `buckyos aiws text replace <ids["<id>-d"]> <id> --file <md>` of one Markdown block, which writes the same
// thing when run again.

const HERE = new URL("./", import.meta.url);
const at = (path: string) => new URL(path, HERE);

type Inline = { type: "text"; text: string; marks?: { type: string }[] } | { type: "hard_break" };
type Block = { id: string; name: string; heading?: number; text: Inline[]; about: string };
interface Template {
  id: string;
  title: string;
  description: string;
  canvas: string;
  params: Record<string, { type: "string"; title: string; default?: string }>;
  meta: Record<string, unknown>;
  blocks: Block[];
}

const t = (text: string, ...marks: string[]): Inline => ({ type: "text", text, ...(marks.length ? { marks: marks.map((type) => ({ type })) } : {}) });
const br: Inline = { type: "hard_break" };
const STORY = [t("Story headline", "strong"), br, t("Two or three sentences: what happened and why it matters to this reader."), br, t("Original ↗ · source")];
const STORY_ABOUT = "a story: **headline**, then 2–3 sentences, then [Original ↗](url) · domain, as one paragraph (line breaks: a trailing \\); its picture is a Block added after it";
const FILL = 'text replace <ids["<role>-d"]> <role> --file <md> (one Markdown block: a heading, or one paragraph whose lines end in \\)';
const PICTURE = 'add <root_id> --asset <cyfile:…> --after <ids[story]> --id <unique> (400 px wide or more)';

const stories = (prefix: string, label: string, n: number): Block[] =>
  Array.from({ length: n }, (_, i) => ({ id: `${prefix}-i${i + 1}`, name: `${label} story ${i + 1}`, text: STORY, about: STORY_ABOUT }));

const morningSections = [1, 2, 3].flatMap((s): Block[] => [
  { id: `s${s}-title`, name: `Section ${s}`, heading: 2, text: [t(`Section ${s}`)], about: `section ${s} title: a heading of a few words` },
  ...stories(`s${s}`, `Section ${s}`, 3),
]);

const TEMPLATES: Template[] = [
  {
    id: "morning",
    title: "Morning paper",
    description: "A reading paper for a Topic, a new canvas for every issue (morning or evening): a dateline, a lead, 3–4 sections of 2–5 stories with their pictures, and an analysis.",
    canvas: "{{params.topic}} · {{params.date}} {{params.edition}}",
    params: {
      topic: { type: "string", title: "Topic" },
      date: { type: "string", title: "Date of the issue, as the reader says it" },
      edition: { type: "string", title: "Edition (morning, evening, No. 12…), may be empty", default: "" },
    },
    meta: { kind: "reading", mode: "issue", workspace: "paper-reading", layout: "flow", sections: "3–4 sections of 2–5 stories; remove unused Blocks, add more after the last story of a section", fill: FILL, picture: PICTURE, unused: "rm <ids[role]>" },
    blocks: [
      { id: "hd", name: "Dateline", text: [t("Date · edition · how many stories from how many sources")], about: "dateline, one plain line (no italics: CJK has none): date and time, edition, how many stories from how many sources" },
      { id: "lead", name: "Lead", text: [t("The lead: two or three sentences on what matters most in this issue.")], about: "the lead: 2–3 sentences on what matters most in this issue; an answer to a question a reader left" },
      ...morningSections,
      { id: "analysis", name: "Analysis", text: [t("Analysis", "strong"), br, t("What the stories add up to, and what to watch next.")], about: "**Analysis** (in the reader's language), then what the stories add up to and what to watch next, as one paragraph" },
    ],
  },
  {
    id: "season",
    title: "Season paper",
    description: "A reading paper that follows a season or an event on one canvas: a dateline, the latest rewritten in place at the top, and dated updates below it, the newest first.",
    canvas: "{{params.topic}}",
    params: { topic: { type: "string", title: "Topic" } },
    meta: { kind: "reading", mode: "living", workspace: "paper-reading", layout: "flow", updates: "newest first: a new update's Blocks go right after ids.latest — its title, then its stories, each followed by its picture", fill: FILL, picture: PICTURE, unused: "rm <ids[role]>" },
    blocks: [
      { id: "hd", name: "Dateline", text: [t("What this paper follows · since when · last updated")], about: "dateline, one plain line (no italics): what is followed, since when, last updated (rewritten at every update)" },
      { id: "latest", name: "Latest", text: [t("Latest", "strong"), br, t("Where things stand now, in two to four sentences; rewritten at every update.")], about: "**Latest** with the date, then where things stand now in 2–4 sentences, as one paragraph; rewritten in place at every update" },
      { id: "u1-title", name: "Update 1", heading: 2, text: [t("Date · what happened")], about: "the first update's title: its date and what happened, a heading" },
      ...stories("u1", "Update 1", 2),
    ],
  },
];

function flag(name: string): string | undefined {
  const i = Deno.args.indexOf(name);
  return i >= 0 ? Deno.args[i + 1] : undefined;
}

let seq = 0;
async function rpc(base: string, method: string, params: Record<string, unknown>): Promise<Record<string, unknown>> {
  const response = await fetch(base, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ method, params, sys: [++seq, "tok-author"] }) });
  const body = await response.json();
  if (body.error) throw new Error(`${method}: ${JSON.stringify(body.error)}`);
  if (body.result?.ok === false || (method === "doc.commit" && body.result?.status !== "accepted")) throw new Error(`${method}: ${JSON.stringify(body.result)}`);
  return body.result;
}

/** Order keys b, c, d…: base36, never ending in 0. */
const key = (i: number) => String.fromCharCode(98 + i);

function operations(tpl: Template): Record<string, unknown>[] {
  const content = `${tpl.id}-content`;
  const ops: Record<string, unknown>[] = [
    { op: "entity.create", entity_id: content, type_id: "buckyos.container", parent_id: "canvas-content", order_key: "b", payload: { kind: "folder", title: tpl.canvas, system: "surface_content", surface_id: tpl.id } },
    { op: "entity.create", entity_id: tpl.id, type_id: "buckyos.container", parent_id: "surfaces", order_key: "b", payload: { kind: "surface", layout: { mode: "flow" }, title: tpl.canvas, content_folder_id: content } },
  ];
  tpl.blocks.forEach((b, i) => {
    const node = b.heading
      ? { type: "heading", attrs: { block_id: b.id, level: b.heading }, content: b.text }
      : { type: "paragraph", attrs: { block_id: b.id }, content: b.text };
    ops.push({ op: "entity.create", entity_id: `${b.id}-d`, type_id: "buckyos.richtext", parent_id: content, order_key: key(i), name: b.name, payload: { content: { type: "doc", content: [node] } } });
    ops.push({ op: "entity.create", entity_id: b.id, type_id: "buckyos.cell", parent_id: tpl.id, order_key: key(i), name: b.id, payload: { view: { type: "richtext" }, source_ref: { entity_id: `${b.id}-d` } } });
  });
  return ops;
}

async function exportAll(base: string): Promise<{ items: Record<string, unknown>[]; files: Map<string, Uint8Array> }> {
  const items: Record<string, unknown>[] = [];
  const files = new Map<string, Uint8Array>();
  for (const tpl of TEMPLATES) {
    const ws = String((await rpc(base, "ws.create", { title: tpl.title })).workspace_id);
    const info = await rpc(base, "ws.get_info", { workspace_id: ws });
    await rpc(base, "doc.commit", { protocol_version: "1.2", workspace_id: ws, epoch: info.epoch, idempotency_key: crypto.randomUUID(), message: `template ${tpl.id}`, operations: operations(tpl) });
    const meta = { ...tpl.meta, roles: Object.fromEntries(tpl.blocks.map((b) => [b.id, b.about])) };
    const r = await rpc(base, "ext.export_template", { workspace_id: ws, surfaces: [tpl.id], template: { id: tpl.id, title: tpl.title, description: tpl.description, params: tpl.params, meta, category: "paper" } });
    if ((r.controls as unknown[]).length > 0) throw new Error(`${tpl.id} needs controls: ${JSON.stringify(r.controls)}`);
    items.push(r.template as Record<string, unknown>);
    for (const f of r.files as { path: string; base64: string }[]) files.set(f.path, Uint8Array.from(atob(f.base64), (c) => c.charCodeAt(0)));
  }
  return { items, files };
}

async function main() {
  const bin = flag("--bin") ?? Deno.env.get("AIWS_BIN") ?? at("../../../../target/debug/aiworkspace").pathname;
  const tmp = await Deno.makeTempDir({ prefix: "paper-make-" });
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const port = (listener.addr as Deno.NetAddr).port;
  listener.close();
  await Deno.writeTextFile(`${tmp}/tokens.json`, JSON.stringify({ tokens: { "tok-author": { principal: "author" } } }));
  const server = new Deno.Command(bin, {
    args: ["--data-dir", `${tmp}/data`, "--listen", `127.0.0.1:${port}`, "--auth-file", `${tmp}/tokens.json`, "--log-level", "warn"],
    env: { AIWS_MEDIA_PORT: "off" },
    stdout: "null",
  }).spawn();
  try {
    const base = `http://127.0.0.1:${port}/kapi/aiworkspace`;
    for (let i = 0; ; i++) {
      if (await fetch(`${base}/healthz`).then((r) => r.ok, () => false)) break;
      if (i > 300) throw new Error(`${bin} did not start`);
      await new Promise((r) => setTimeout(r, 100));
    }
    const { items, files } = await exportAll(base);
    const manifestPath = at("aiws-manifest.json");
    const before = await Deno.readTextFile(manifestPath).then((s) => JSON.parse(s).workspace_templates, () => null);
    await Deno.remove(at("templates/"), { recursive: true }).catch(() => undefined);
    for (const [path, bytes] of files) {
      await Deno.mkdir(at(path.slice(0, path.lastIndexOf("/") + 1)), { recursive: true });
      await Deno.writeFile(at(path), bytes);
    }
    const manifest = { manifest_version: 6, purpose: "aiws", host_api: {}, controls: [], workspace_templates: items };
    await Deno.writeTextFile(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`);
    const appPath = at("app.json");
    const app = JSON.parse(await Deno.readTextFile(appPath));
    if (before !== null && JSON.stringify(before) !== JSON.stringify(items)) {
      const [major, minor, patch] = String(app.version).split(".").map(Number);
      app.version = `${major}.${minor}.${patch + 1}`;
      await Deno.writeTextFile(appPath, `${JSON.stringify(app, null, 2)}\n`);
    }
    console.log(JSON.stringify({ version: app.version, templates: items.map((i) => ({ id: i.id, digest: i.digest })) }));
  } finally {
    server.kill("SIGKILL");
    await server.status;
    await Deno.remove(tmp, { recursive: true }).catch(() => undefined);
  }
}

if (import.meta.main) await main();
