// The source of the `team-trip` package (notepads/aiws-scene-template-schema-todo.md §3.10, S15; directory control TODO
// C16): one scene template, `team-trip`, built as five flow pages in a standalone aiworkspace and exported with
// `ext.export_template` into aiws-manifest.json and templates/team-trip/ beside this file. Change it here, run it again
// and commit what it writes; when the template changed it raises the patch version in app.json (a library refuses other
// content at a version it holds). The build packs this folder as aiws-packages/team-trip-<version>.pikg
// (src/tools/finish_agent_tools_copy.py) and every owner's library gets it preinstalled.
//
//   deno run -A make.ts [--bin <aiworkspace>]    the binary: --bin, $AIWS_BIN, else src/target/debug/aiworkspace
//
// What a new workspace gets without any wish or model (Q2): the pages, the companions group (the trip's people, from
// `members`), the place table (with the lodging), the team tips (from `notes`), the trip summary record (destination and
// dates by placeholder) and the photo page with its "Other" directory. One directory per place is added as places come
// (the Agent's manual, references/content.md "Photo and file directories"): the template's own place table is empty, so
// it carries no per-place directory. The three wishes are only there to be run when someone asks (Q3).

const HERE = new URL("./", import.meta.url);
const at = (path: string) => new URL(path, HERE);

const SCHEMA = "https://ndn.buckyos.org/schemas/team-trip/v0.json";
const TEMPLATE = {
  id: "team-trip",
  title: "Team trip",
  description: "A trip of a group of friends or a team: the day-by-day plan, the places on a map, bookings and the things to do before leaving, the team's tips (diets, mobility), and one photo folder per place. The people who go can read and edit all of it; on a photo folder they add photos and remove only their own.",
  category: "workspace",
};
const COMPANIONS = "companions";
/** The companions' capabilities on the whole workspace (parent TODO T16), and on a photo directory (directory TODO §3.1). */
const EVERYWHERE = ["read", "append", "update", "delete", "structure", "comment", "export"];
const ON_PHOTOS = { allow: ["read", "append", "comment", "export"], deny: ["update", "delete", "structure"] };

/** The data the template asks for (team-trip v0) and what is done with it: nothing but mechanical bindings. */
const DATA = {
  schema: SCHEMA,
  wizard: {
    steps: [
      { title: "Where and when", fields: ["/destination", "/dates"] },
      { title: "Who goes", description: "People with a BuckyOS account join the companions group; the others are only listed.", fields: ["/members"] },
      { title: "Team tips", description: "Diets, mobility and anything else the plans should keep in mind.", fields: ["/notes"] },
      { title: "Where we stay", fields: ["/lodging"] },
    ],
  },
  bindings: [
    { from: "/members", to: "group", group: COMPANIONS },
    { from: "/lodging", to: "table", table: "places", fields: { title: "/name", address: "/address", lat: "/geo/lat", lon: "/geo/lon", category: { const: "lodging" } } },
    { from: "/notes", to: "table", table: "tips", fields: { who: "/member", kind: "/kind", text: "/text" } },
  ],
};

type Op = Record<string, unknown>;
type Field = Record<string, unknown>;
const opt = (ids: string[]) => ids.map((id) => ({ option_id: id, label: id[0].toUpperCase() + id.slice(1).replace(/-/g, " ") }));

// the standard tables' fields (schemas/standard-tables.md; websdk aiws_schedule.ts todoFields / calendarFields / placeFields)
const CALENDAR: Field[] = [
  { field_id: "title", name: "Title", type: "text", required: true },
  { field_id: "all_day", name: "All day", type: "boolean", nullable: true },
  { field_id: "start", name: "Start", type: "datetime", nullable: true },
  { field_id: "end", name: "End", type: "datetime", nullable: true },
  { field_id: "start_date", name: "Start date", type: "date", nullable: true },
  { field_id: "end_date", name: "End date", type: "date", nullable: true },
  { field_id: "status", name: "Status", type: "select", nullable: true, options: opt(["confirmed", "tentative", "cancelled"]) },
  { field_id: "ext", name: "Extension", type: "json", nullable: true },
];
const PLACE: Field[] = [
  { field_id: "title", name: "Name", type: "text", required: true },
  { field_id: "address", name: "Address", type: "text", nullable: true },
  { field_id: "lat", name: "Latitude", type: "number", nullable: true },
  { field_id: "lon", name: "Longitude", type: "number", nullable: true },
  { field_id: "category", name: "Category", type: "select", nullable: true, options: opt(["sight", "food", "lodging", "transport", "shop", "other"]) },
  { field_id: "day", name: "Day", type: "number", nullable: true },
  { field_id: "date", name: "Date", type: "date", nullable: true },
  { field_id: "order", name: "Order", type: "text", nullable: true },
  { field_id: "note", name: "Note", type: "text", nullable: true },
  { field_id: "url", name: "Link", type: "text", nullable: true },
  { field_id: "ext", name: "Extension", type: "json", nullable: true },
];
const TODO: Field[] = [
  { field_id: "title", name: "Title", type: "text", required: true },
  { field_id: "status", name: "Status", type: "select", required: true, default: "todo", options: opt(["todo", "doing", "done"]) },
  { field_id: "due", name: "Due", type: "date", nullable: true },
  { field_id: "order", name: "Order", type: "text", nullable: true },
  { field_id: "done_at", name: "Completed at", type: "datetime", nullable: true },
  { field_id: "ext", name: "Extension", type: "json", nullable: true },
];
// the template's own tables
const TRIP: Field[] = [
  { field_id: "title", name: "Trip", type: "text", required: true },
  { field_id: "destination", name: "Destination", type: "text", nullable: true },
  { field_id: "start_date", name: "From", type: "text", nullable: true },
  { field_id: "end_date", name: "To", type: "text", nullable: true },
];
const TIPS: Field[] = [
  { field_id: "who", name: "Who", type: "text", required: true },
  { field_id: "kind", name: "Kind", type: "select", nullable: true, options: opt(["diet", "mobility", "other"]) },
  { field_id: "text", name: "Tip", type: "text", required: true },
];
const BOOKINGS: Field[] = [
  { field_id: "title", name: "Booking", type: "text", required: true },
  { field_id: "kind", name: "Kind", type: "select", nullable: true, options: opt(["lodging", "transport", "ticket", "restaurant", "other"]) },
  { field_id: "date", name: "Date", type: "date", nullable: true },
  { field_id: "status", name: "Status", type: "select", nullable: true, options: opt(["to-book", "booked", "cancelled"]) },
  { field_id: "confirmation", name: "Confirmation", type: "text", nullable: true },
  { field_id: "url", name: "Link", type: "text", nullable: true },
  { field_id: "note", name: "Note", type: "text", nullable: true },
  { field_id: "ext", name: "Extension", type: "json", nullable: true },
];

/** The pages (Surfaces); their ids are `page-<name>`, the tables keep the plain names the bindings use. */
const PAGES = [
  { id: "page-itinerary", title: "Itinerary" },
  { id: "page-places", title: "Places" },
  { id: "page-bookings", title: "Bookings" },
  { id: "page-tips", title: "Team tips" },
  { id: "page-photos", title: "Photos" },
];
const content = (page: string) => `${page}-content`;

const table = (id: string, page: string, order: string, name: string, fields: Field[], schema?: string): Op => ({
  op: "entity.create", entity_id: id, type_id: "buckyos.table-source", parent_id: content(page), order_key: order, name,
  ...(schema ? { schema_id: schema } : {}), payload: { title_field_id: fields[0].field_id, fields },
});
const tableBlock = (id: string, page: string, order: string, source: string, title: string): Op => ({
  op: "entity.create", entity_id: id, type_id: "buckyos.cell", parent_id: page, order_key: order, payload: { view: { type: "table" }, source_ref: { entity_id: source }, title },
});
const dataControl = (id: string, page: string, order: string, kind: string, title: string, bindings: Record<string, unknown>): Op => ({
  op: "entity.create", entity_id: id, type_id: "buckyos.container", parent_id: page, order_key: order, payload: { kind, layout: { mode: "data" }, title, bindings },
});
const text = (id: string, page: string, order: string, name: string, paragraph: string): Op[] => [
  { op: "entity.create", entity_id: `${id}-d`, type_id: "buckyos.richtext", parent_id: content(page), order_key: order, name,
    payload: { content: { type: "doc", content: [{ type: "paragraph", attrs: { block_id: id }, content: [{ type: "text", text: paragraph }] }] } } },
  { op: "entity.create", entity_id: id, type_id: "buckyos.cell", parent_id: page, order_key: order, payload: { view: { type: "richtext" }, source_ref: { entity_id: `${id}-d` } } },
];
const follow = (...ids: string[]) => ids.map((entity_id) => ({ entity_id, version: { mode: "follow" } }));
const wish = (id: string, page: string, order: string, title: string, prompt: string, inputs: string[], output: string): Op[] => [
  { op: "entity.create", entity_id: `${id}-w`, type_id: "buckyos.wish", parent_id: content(page), order_key: order, name: title,
    payload: { title, prompt, executor: "xllm", output_mode: "overwrite", inputs: follow(...inputs), output: { container_id: content(page), surface_id: page, name: output } } },
  { op: "entity.create", entity_id: id, type_id: "buckyos.cell", parent_id: page, order_key: order, payload: { view: { type: "wish" }, source_ref: { entity_id: `${id}-w` }, title } },
];

function operations(): Op[] {
  const ops: Op[] = PAGES.flatMap((p, i) => [
    { op: "entity.create", entity_id: content(p.id), type_id: "buckyos.container", parent_id: "canvas-content", order_key: String.fromCharCode(98 + i), payload: { kind: "folder", title: p.title, system: "surface_content", surface_id: p.id } },
    { op: "entity.create", entity_id: p.id, type_id: "buckyos.container", parent_id: "surfaces", order_key: String.fromCharCode(98 + i), payload: { kind: "surface", layout: { mode: "flow" }, title: p.title, content_folder_id: content(p.id) } },
  ]);
  const rest: Op[] = [
    // the itinerary: the trip summary (the one record the wishes read), the plan by day, a wish to draft it
    table("trip", "page-itinerary", "b", "Trip summary", TRIP),
    { op: "table.insert_records", source_id: "trip", records: [{ record_id: "summary", values: {
      title: "Trip to {{data:/destination/name}}", destination: "{{data:/destination/name}}", start_date: "{{data:/dates/start_date}}", end_date: "{{data:/dates/end_date}}" } }] },
    tableBlock("trip-1", "page-itinerary", "b", "trip", "{{data:/destination/name}}, {{data:/dates/start_date}} – {{data:/dates/end_date}}"),
    table("itinerary-events", "page-itinerary", "c", "Itinerary", CALENDAR, "buckyos.calendar@1"),
    dataControl("itinerary-1", "page-itinerary", "c", "calendar", "Day by day", { events: { entity_id: "itinerary-events" } }),
    ...wish("itinerary-wish", "page-itinerary", "d", "Draft the day-by-day plan",
      "Draft a plan for every day of the trip in the trip summary, from its first date to its last: 2–4 places a day that are close to each other, with a rough time of day for each. Keep every tip of the team tips in mind (a diet, a mobility limit such as no long stairs). Use the places already listed where they fit. Give each day as a list of places with their address and the time.",
      ["trip", "tips", "places"], "Draft plan"),
    // the places: the map of the place table (lodging comes from the data), a wish for restaurants
    table("places", "page-places", "b", "Places", PLACE, "buckyos.place@1"),
    dataControl("places-map", "page-places", "b", "map", "Map", { places: [{ entity_id: "places" }] }),
    tableBlock("places-1", "page-places", "c", "places", "All places"),
    ...wish("places-wish", "page-places", "d", "Restaurant ideas",
      "Suggest 5–10 restaurants at the destination of the trip summary that suit everyone in the team tips (each diet, each mobility limit), near the places already listed. For each: its name, address, the kind of food, why it suits the team, and a link.",
      ["trip", "tips", "places"], "Restaurant ideas"),
    // bookings and the things to do before leaving
    table("bookings", "page-bookings", "b", "Bookings", BOOKINGS),
    tableBlock("bookings-1", "page-bookings", "b", "bookings", "Bookings"),
    table("todos", "page-bookings", "c", "Before we go", TODO, "buckyos.todo@1"),
    dataControl("todos-1", "page-bookings", "c", "todo", "Before we go", { items: { entity_id: "todos" } }),
    ...wish("bookings-wish", "page-bookings", "d", "Before-we-go checklist",
      "List what the team has to do before leaving for the trip in the trip summary: documents, bookings not yet in the bookings table, money, things to pack (mind the team tips), with a date by which each should be done.",
      ["trip", "tips", "bookings"], "Checklist"),
    // the team's tips: everyone reads and edits them
    table("tips", "page-tips", "b", "Team tips", TIPS),
    tableBlock("tips-1", "page-tips", "b", "tips", "Diets, mobility and other tips"),
    // photos: one directory per place (added with the places), and one for the rest
    ...text("photos-intro", "page-photos", "a", "About the photos", "Put each photo in the folder of the place it was taken; the rest go to Other. Everyone adds photos and removes only their own."),
    { op: "entity.create", entity_id: "photos-other-d", type_id: "buckyos.dir", parent_id: content("page-photos"), order_key: "z", name: "Other", payload: { members: {} } },
    { op: "entity.create", entity_id: "photos-other", type_id: "buckyos.cell", parent_id: "page-photos", order_key: "z", payload: { view: { type: "directory" }, source_ref: { entity_id: "photos-other-d" }, title: "Other" } },
  ];
  // the tables first: a wish names its inputs, which must exist
  const isTable = (o: Op) => o.type_id === "buckyos.table-source";
  return [...ops, ...rest.filter(isTable), ...rest.filter((o) => !isTable(o))];
}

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

async function exportTemplate(base: string): Promise<{ item: Record<string, unknown>; files: Map<string, Uint8Array> }> {
  const ws = String((await rpc(base, "ws.create", { title: TEMPLATE.title })).workspace_id);
  const info = await rpc(base, "ws.get_info", { workspace_id: ws });
  await rpc(base, "doc.commit", { protocol_version: "1.2", workspace_id: ws, epoch: info.epoch, idempotency_key: crypto.randomUUID(), message: `template ${TEMPLATE.id}`, operations: operations() });
  // the permission design: the companions group over the whole workspace, less on the photo directories
  await rpc(base, "acl.set_group", { workspace_id: ws, group_id: COMPANIONS, title: "Companions", description: "The people who go on the trip" });
  await rpc(base, "acl.set", { workspace_id: ws, changes: [
    { subject: `@${COMPANIONS}`, resource: "/", allow: EVERYWHERE },
    { subject: `@${COMPANIONS}`, resource: "photos-other-d", ...ON_PHOTOS },
  ] });
  const r = await rpc(base, "ext.export_template", { workspace_id: ws, surfaces: PAGES.map((p) => p.id), template: { ...TEMPLATE, data: DATA } });
  if ((r.controls as unknown[]).length > 0) throw new Error(`${TEMPLATE.id} needs controls: ${JSON.stringify(r.controls)}`);
  const files = new Map<string, Uint8Array>();
  for (const f of r.files as { path: string; base64: string }[]) files.set(f.path, Uint8Array.from(atob(f.base64), (c) => c.charCodeAt(0)));
  if (![...files.keys()].includes(`templates/${TEMPLATE.id}/permissions.json`)) throw new Error("the export carries no permission design");
  return { item: r.template as Record<string, unknown>, files };
}

async function main() {
  const bin = flag("--bin") ?? Deno.env.get("AIWS_BIN") ?? at("../../../../target/debug/aiworkspace").pathname;
  const tmp = await Deno.makeTempDir({ prefix: "team-trip-make-" });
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
    const { item, files } = await exportTemplate(base);
    const manifestPath = at("aiws-manifest.json");
    const before = await Deno.readTextFile(manifestPath).then((s) => JSON.parse(s).workspace_templates, () => null);
    await Deno.remove(at("templates/"), { recursive: true }).catch(() => undefined);
    for (const [path, bytes] of files) {
      await Deno.mkdir(at(path.slice(0, path.lastIndexOf("/") + 1)), { recursive: true });
      await Deno.writeFile(at(path), bytes);
    }
    // manifest 7: a template's `data` (scene templates)
    const manifest = { manifest_version: 7, purpose: "aiws", host_api: {}, controls: [], workspace_templates: [item] };
    await Deno.writeTextFile(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`);
    const appPath = at("app.json");
    const app = JSON.parse(await Deno.readTextFile(appPath));
    if (before !== null && JSON.stringify(before) !== JSON.stringify([item])) {
      const [major, minor, patch] = String(app.version).split(".").map(Number);
      app.version = `${major}.${minor}.${patch + 1}`;
      await Deno.writeTextFile(appPath, `${JSON.stringify(app, null, 2)}\n`);
    }
    console.log(JSON.stringify({ version: app.version, template: { id: item.id, digest: item.digest } }));
  } finally {
    server.kill("SIGKILL");
    await server.status;
    await Deno.remove(tmp, { recursive: true }).catch(() => undefined);
  }
}

if (import.meta.main) await main();
