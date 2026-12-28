import { isDeepStrictEqual as equal } from "node:util";
import { bookingConfig, bookingSecondary, tasks, notesDefaults, notesWall, phoneBar, phoneMap, photoDefaults, placeDetail, setDefinition, shareTargets, upgradeDefinitions,
  checkin, visitBindings, visit_fields, preparationIds, prepLayout } from "./make.ts";
import { stations } from "./art.ts";
import { active, filter, stopFields as defaults } from "./src/overview.ts";
import { stopFields, stopOrder, strings, textOf } from "../../../../frame/aiworkspace/controls/stops.ts";

// doc.read returns different untyped JSON payloads for each entity and selector.
// deno-lint-ignore no-explicit-any
type Wire = Record<string, any>;
type Row = { record_id: string; values: Wire; revs: Record<string, number> };
type Group = { group_id: string; title: string };
type RPC = (method: string, params?: Wire) => Promise<Wire>;

export function connect(endpoint: string, token: string): RPC {
  const url = new URL(endpoint);
  if (url.protocol !== "https:" && !(url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname))) {
    throw Error("Use HTTPS or a local loopback service.");
  }
  if (!token || url.username || url.password || url.search || url.hash) throw Error("Use AIWS_TOKEN for credentials.");
  let seq = 0;
  return async (method, params = {}) => {
    const response = await fetch(url, {
      method: "POST", redirect: "error", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ method, params, sys: [++seq, token] }),
    });
    if (!response.ok) throw Error(method + " HTTP " + response.status);
    const { result, error } = await response.json();
    if (error || !result || result.ok === false) throw Error(method + " " + JSON.stringify(error || result));
    return result;
  };
}

async function allRows(rpc: RPC, entity_id: string): Promise<Row[]> {
  const rows: Row[] = [];
  let cursor;
  do {
    const { content } = await rpc("doc.read", { entity_id, selector: { kind: "table_query", tree: false, limit: 1000, cursor } });
    rows.push(...content.rows);
    cursor = content.next_cursor;
    if (!cursor && rows.length !== content.total) throw Error("Incomplete read of " + entity_id);
  } while (cursor);
  return rows;
}

// Local accounts must have a single explicit DID in the roster. Display names,
// membership in a group and the current viewer are never identity evidence.
const did = (s: string) => /^did:[a-z0-9]+:[^\s]+$/.test(s);
export function mapRows(rows: Row[], roster: Row[], groups: Group[], oldFields: Wire, baseDate?: string) {
  const resolve = (id: string) => {
    if (did(id)) return id;
    const matches = new Set(roster.filter(r => r.values.user_id === id).map(r => textOf(r.values.did)));
    const [one] = matches;
    return matches.size === 1 && did(one) ? one : "";
  };
  // Reproduce the previous reader's day index, including an absolute date
  // matching a relative day. Unresolved dates retain the old fallback order.
  const compare = stopOrder(stopFields({ ...defaults, order: "order", ...oldFields, view_order: false }), date => {
    if (/^D-?\d+$/.test(date)) return Number(date.slice(1));
    const offset = Date.parse(date) - Date.parse(baseDate ?? "");
    return Number.isFinite(offset) ? offset / 86_400_000 : null;
  });
  const changes: Wire[] = [];
  const routeNames = new Set<string>();
  const shared: string[] = [];
  const items = rows.slice().sort(compare).map(({ record_id, values: v, revs }, index) => {
    if (textOf(v.route)) routeNames.add(v.route);
    const group = textOf(v.group);
    const scoped = group && group !== "共同";
    const matches = scoped ? groups.filter(g => g.group_id === group || g.title === group) : [];
    const people = strings(v.members).map(resolve);
    const review = !!(scoped && matches.length !== 1 || people.includes("") || textOf(v.member_names) ||
      v.audience === "pending" || v.audience === "members" && !(scoped || people.length));
    const next: Wire = {
      sort_key: (index + 1).toString(36).padStart(7, "0") + "h",
      audience: review ? "pending" : scoped || people.length ? "members" : "all",
    };
    if (!review && matches.length) next.group_ids = [matches[0].group_id];
    if (!review && people.length) next.members = [...new Set(people)];
    if (next.audience === "all" && !textOf(v.route)) shared.push(record_id);
    for (const [field_id, value] of Object.entries(next)) {
      if (!equal(value, v[field_id])) changes.push({ record_id, field_id, value, expect: { rev: revs[field_id] ?? 0 } });
    }
    return { record_id, date: v.date, title: v.title, before: {
      group: v.group, audience: v.audience, members: v.members, member_names: v.member_names, route: v.route,
    }, next, review };
  });
  // Match the old query exactly. A common activity without that text is
  // reported separately so the owner can choose a group-based query instead.
  const routes = [...routeNames].sort().map((title, i) => ({
    record_id: "legacy-" + (i + 1),
    values: { title, filter: { legacy_route: title }, color: "#087e73", description: "沿用原路线文本，请核对共同活动。" },
  }));
  return { items, changes, routes, shared };
}

const cmp = (field_id: string, value: unknown, operator = "eq") => ({ op: "cmp", field_id, operator, value });
const legacyTerms = [
  cmp("date", { $param: "day" }),
  ...["group", "member"].map(id => ({
    op: "or", when: { $param: id }, args: [
      id === "group" ? cmp("group", "共同") : cmp("audience", "all"),
      cmp(id === "group" ? "group" : "members", { $param: id }),
    ],
  })),
  cmp("route", { $param: "route" }),
  cmp("place", { $param: "tag", lookup_tokens: "tags" }, "in"),
];

// Replace only the stock top-level conjuncts. Extra and nested predicates
// remain intact, including any condition a user added to the old Block.
export function upgradeFilter(old: Wire | undefined) {
  const args: Wire[] = [];
  function collect(term: Wire) {
    if (term.op === "and") term.args.forEach(collect);
    else if (!legacyTerms.some(t => equal(t, term))) args.push(term);
  }
  if (old) collect(old);
  return { op: "and", args: [...filter.args, ...args] };
}

function appendMissing(current: Wire[], target: Wire[], key: string) {
  return [...current, ...target.filter(t => !current.some(c => c[key] === t[key]))];
}

function tableConfig(old: Wire, target: Wire) {
  const config = { ...target, ...old };
  for (const key of ["forms", "displays"]) {
    const previous: Wire[] = old[key] ?? [];
    config[key] = appendMissing(target[key] ?? [], previous, "id").map(item => {
      const prior = previous.find(p => p.id === item.id);
      if (item.id === "place-edit" && prior) return { ...item, ...prior };
      return prior?.filter ? { ...item, filter: prior.filter } : item;
    });
  }
  return config;
}

function blockUpdates(id: string, old: Wire, target: Wire) {
  const updates: Wire = {};
  const day = /^trip-day-\d+-plan$/.test(id);
  const config = { ...old.config, ...target.config };
  if (target.bindings) updates.bindings = { ...old.bindings, ...target.bindings };
  if (updates.bindings) {
    for (const key of Object.keys(visitBindings)) if (old.bindings?.[key]) updates.bindings[key] = old.bindings[key];
  }
  for (const key of ["item_fields", "visit_fields"]) {
    if (target.config?.[key]?.checkin && old.config?.[key]) config[key] = { ...config[key], ...old.config[key] };
  }
  if (target.on) updates.on = { ...old.on, ...target.on };
  if (target.sorts) updates.sorts = target.sorts;
  if (target.fields) updates.fields = appendMissing(old.fields ?? [], target.fields, "field_id");
  if (target.config?.context_actions) {
    const original = old.config?.context_actions;
    const prior = original?.record;
    const records = Array.isArray(prior) ? prior : prior ? [prior] : [];
    config.context_actions = { ...target.config.context_actions, ...original,
      record: [...records, ...target.config.context_actions.record.filter((action: Wire) =>
        !records.some((r: Wire) => r.instance?.entity_id === action.instance.entity_id && r.source?.entity_id === action.source.entity_id))] };
  }
  if (target.config?.toolbar && old.config?.toolbar?.zones?.quick?.selection) {
    const toolbar = structuredClone(old.config.toolbar);
    toolbar.zones.quick.selection = { ...target.config.toolbar.zones.quick.selection, ...toolbar.zones.quick.selection };
    config.toolbar = toolbar;
  }
  if (id === "overview-table") updates.filter = upgradeFilter(old.filter);
  if (day) {
    updates.filter = old.filter ? { op: "and", args: [active, old.filter] } : active;
    config.card = { ...config.card, style: "cover" };
    delete config.filter_presets;
    delete config.item_fields.mine;
  }
  if (target.config?.tree_date_field) delete config.stop_order;
  if (target.config?.params) {
    config.params = { ...target.config.params,
      definitions: appendMissing(target.config.params.definitions, old.config?.params?.definitions ?? [], "id") };
  }
  if (target.config?.mode) {
    config.mode = old.config?.mode ?? config.mode;
    config.task = old.config?.task ?? config.task;
  }
  if (old.config?.layout) config.layout = old.config.layout;
  if (old.config?.theme) config.theme = old.config.theme;
  if (target.config) updates.config = config;
  return updates;
}

const newTables = ["trip_routes", "current_activities", "notices"];
const newBlocks = ["planning", "prepare-map"];
const existing = ["organizer", "trip-bar", "finish-trip", "prep-orders", "coverage", "overview-table", "places-map",
  "plan-1", "itinerary-1", "page-itinerary", "page-prep", "page-bookings", "page-photos",
  "photos", "all-photos"];

export function phoneUpdates(table: Wire, page: Wire, map: Wire, bar: Wire) {
  const definition = bar.content.payload.def_ref?.entity_id;
  const stops = map.payload.bindings?.stops;
  const list = table.payload;
  if (list.view?.type !== "html" || list.config?.mode !== "plan" || list.source_ref?.entity_id !== "plan" ||
    !definition || list.def_ref?.entity_id !== definition || bar.content.payload.config?.mode !== "bar" ||
    bar.content.payload.config.map?.entity_id !== "places-map" || bar.content.payload.bindings?.stops?.entity_id !== "plan" ||
    map.payload.kind !== "map" || map.payload.config?.list?.entity_id !== "overview-table" ||
    stops?.entity_id !== "plan" || stops.selector?.kind !== "table_query") {
    throw Error("Custom Overview bindings. Inspect this copy before conversion.");
  }
  const target = { entity_id: "places-map" };
  const config = { extend_to_edges: target, ...structuredClone(page.payload.config) };
  const selection = config.toolbar?.zones?.quick?.selection;
  if (selection?.source?.entity_id === "plan" && !selection.map) selection.map = target;
  const placement = structuredClone(bar.placement);
  const original = { anchor: "bottom-left", dx: 8, dy: 8, w: 210, h: 52 };
  if (equal(placement?.viewport?.phone, original)) placement.viewport.phone = phoneBar;
  return { definition, config, placement, map: { ...phoneMap, ...map.payload.config } };
}

export function placeDetailUpdate(map: Wire, bar: Wire, album: boolean, warnings: string[]) {
  const { config = {}, bindings = {} } = map;
  const local = (ref: Wire | undefined, id: string) => ref?.entity_id === id &&
    !ref.workspace_id && !ref.selector && (!ref.version || ref.version.mode === "live_head");
  const prior = config.place_detail;
  if (map.kind !== "map" || bindings.stops?.entity_id !== "plan" || !Array.isArray(bindings.places) ||
    !bindings.places.some((r: Wire) => local(r, "places")) || !local(bar.config?.map, "places-map") ||
    bar.config?.mode !== "bar" || !local(bar.bindings?.places, "places") || !local(bar.bindings?.stops, "plan") ||
    (Object.hasOwn(config, "place_detail") && (!prior || typeof prior !== "object" || Array.isArray(prior) ||
      Object.hasOwn(prior, "presenter") && !local(prior.presenter, "trip-bar")))) {
    warnings.push("places-map: custom place detail or bindings retained");
    return {};
  }
  const defaults: Wire = { ...placeDetail };
  const photos = local(bar.bindings?.photos, "photos-d") &&
    (!Object.hasOwn(bindings, "photos") || local(bindings.photos, "photos-d"));
  if (!photos || !album) delete defaults.album;
  return {
    bindings: photos ? { photos: visitBindings.photos, ...bindings } : bindings,
    config: { ...config, place_detail: { ...defaults, ...prior } },
  };
}

export function phonePhotoUpdate(id: keyof typeof photoDefaults, parent: string | undefined, payload: Wire, warnings: string[]) {
  const valid = id === "page-photos" ? parent === "surfaces" && payload.kind === "surface"
    : parent === "page-photos" && payload.view?.type === "directory" && payload.source_ref?.entity_id === "photos-d";
  if (!valid) {
    warnings.push(`${id}: moved or modified`);
    return;
  }
  const config = payload.config ?? {};
  const defaults = photoDefaults[id];
  for (const [key, value] of Object.entries(defaults)) {
    if (Object.hasOwn(config, key) && !equal(config[key], value)) warnings.push(`${id}.config.${key}: custom value retained`);
  }
  return { ...defaults, ...config };
}

export function installedCheckin(outline: Wire[]) {
  const art = new Set(outline.filter(e => e.type_id === "buckyos.asset-ref" && e.parent_id === "trip-art").map(e => e.entity_id));
  const defaults = structuredClone(checkin);
  for (const { name, sticker } of stations) {
    const style = defaults.by_title![name];
    if (!art.has(style.cover!.entity_id)) delete style.cover;
    if (!art.has(style.motif!.entity_id)) {
      const entity_id = "art-kyoto-" + sticker;
      if (art.has(entity_id)) style.motif = { entity_id };
      else delete style.motif;
    }
  }
  return defaults;
}

export function checkinBlock(payload: Wire) {
  const { source_ref, bindings, view } = payload;
  const config = structuredClone(payload.config ?? {});
  const update: Wire = { config };
  if (source_ref?.entity_id === "footprints" && view?.type === "table") {
    update.bindings = { ...visitBindings, ...bindings };
    config.visit_fields = { ...visit_fields, ...config.visit_fields };
  }
  if (source_ref?.entity_id === "plan" && bindings?.footprints?.entity_id === "footprints" && config.item_fields?.checkin) {
    update.bindings = { ...visitBindings, ...bindings };
    config.item_fields = { ...visit_fields, ...config.item_fields };
  }
  if (bindings?.stops?.entity_id === "plan" && config.visit_fields?.checkin) {
    config.visit_fields = { ...visit_fields, ...config.visit_fields };
  }
  const quick = config.toolbar?.zones?.quick;
  if (quick?.selection?.source?.entity_id === "plan" && quick.selection.place?.entity_id === "places" && Array.isArray(quick.items)) {
    const item = quick.items.find((i: Wire) => i?.action === "footprint" && i.target?.entity_id === "footprints");
    if (item) {
      quick.selection = { ...visit_fields, place_field: visit_fields.place, ...quick.selection };
      item.bindings = { ...visitBindings, ...item.bindings };
    }
  }
  if (!payload.config && !Object.keys(config).length) delete update.config;
  return update;
}

async function noteDetails(rpc: RPC, outline: Wire[]) {
  const targets = [...new Set(outline.filter(e => e.parent_id === notesWall.parent_id && e.view_type === "note")
    .flatMap(e => [e.entity_id, e.source_id]).filter(Boolean))].map(entity_id => ({ entity_id }));
  const details = new Map<string, Wire>();
  for (let i = 0; i < targets.length; i += 100) {
    const { results } = await rpc("doc.read", { targets: targets.slice(i, i + 100) });
    for (const row of results) if (row.content) details.set(row.entity_id, row);
  }
  return details;
}

export function planNotes(outline: Wire[], config: Wire, preferences: Wire, warnings: string[], details: Map<string, Wire>) {
  const byId = new Map(outline.map(e => [e.entity_id, e]));
  const page = byId.get(notesWall.parent_id);
  const folder = byId.get("page-tips-content");
  const tips = byId.get("tips-1");
  const table = byId.get("tips");
  const wall = byId.get(notesWall.entity_id);
  const children = outline.filter(e => e.parent_id === notesWall.parent_id);
  const skip = (why: string) => { warnings.push(why); };
  if (page?.parent_id !== "surfaces" || page.kind !== "surface" || page.content_folder_id !== "page-tips-content" ||
    folder?.parent_id !== "canvas-content" || folder.system !== "surface_content" || folder.surface_id !== page.entity_id) {
    return skip("page-tips: missing, moved or modified surface or content folder");
  }
  if (!tips || tips.parent_id !== page.entity_id || tips.view_type !== "table" || tips.source_id !== "tips" ||
    !table || table.parent_id !== folder.entity_id || table.type_id !== "buckyos.table-source") {
    return skip("tips-1: missing, moved or changed source");
  }
  if (wall) {
    if (wall.parent_id !== page.entity_id || wall.kind !== notesWall.payload.kind ||
      !equal(config.default_note_wall, notesDefaults.default_note_wall) || !equal(config.extend_to_edges, notesDefaults.extend_to_edges)) {
      skip("notes-wall: conflicting id, placement or custom references retained");
    }
    return;
  }
  if (!equal(page.layout, { mode: "flow" }) || config.reading || config.layout || Object.hasOwn(config, "default_note_wall") ||
    Object.hasOwn(config, "extend_to_edges") || tips.placement || tips.order_key !== "b" || preferences.layout !== "cards" ||
    children.some(e => e !== tips && (e.view_type !== "note" || e.placement || e.slot))) {
    return skip("page-tips: custom layout or placement retained");
  }
  const seen = new Set<string>();
  const move: Wire[] = [];
  for (const cell of children) {
    if (cell === tips) continue;
    const read = details.get(cell.entity_id);
    const ref = read?.content.payload.source_ref;
    const source = details.get(cell.source_id);
    const note = source?.content.payload;
    if (cell.locked || seen.has(cell.source_id)) {
      skip(cell.entity_id + (cell.locked ? ": locked" : ": duplicate source"));
      continue;
    }
    if (!read || !source || source.scope !== "shared" || source.type_id !== "buckyos.annotation" ||
      read.content.key_revs.source_ref > read.life_rev || ref?.entity_id !== cell.source_id ||
      ref.selector || ref.workspace_id || (ref.version && ref.version.mode !== "live_head")) {
      skip(cell.entity_id + ": unreadable or changed source retained");
      continue;
    }
    if (note.kind !== "note" || note.range?.kind === "aiws/photo" || "vote" in note || "like" in note || "check" in note ||
      byId.get(note.target?.entity_id)?.type_id === "buckyos.annotation") {
      skip(cell.entity_id + ": not a discussion root");
      continue;
    }
    seen.add(cell.source_id);
    move.push({ entity_id: cell.entity_id, source_id: cell.source_id, order_key: cell.order_key,
      slot: "s" + move.length, rev: cell.struct_rev });
  }
  const moved = new Set(move.map(e => e.entity_id));
  const preserve = outline.filter(e => !moved.has(e.entity_id) && (e === page || e === folder || e.parent_id === page.entity_id || seen.has(e.entity_id) ||
    e.parent_id === folder.entity_id || seen.has(e.target_id) || seen.has(e.source_id))).map(e => e.entity_id);
  return { move, preserve };
}

const legacyPlacement = (x: number, y: number, w: number, h: number, fill = "alternate") => ({
  x, y, w, h, viewport: { anchor: "top-left", device: "phone", fill, w, h },
});
const oldBlocks = [
  ["coverage", legacyPlacement(0, 0, 510, 760)], ["bookings-1", legacyPlacement(530, 0, 850, 370, "primary")],
  ["coverage-1", legacyPlacement(530, 390, 850, 370)], ["expenses-1", legacyPlacement(530, 780, 850, 460)],
  ["bookings-todos", legacyPlacement(0, 780, 510, 460)],
] as const;

export function bookingRows(orders: Row[], todos: Row[]) {
  const ids = new Set(orders.map(row => row.record_id));
  const seeded = new Set(tasks.filter(t => t.values.category === "booking").map(t => t.record_id));
  const changes: Wire[] = [];
  const links: string[] = [];
  for (const { record_id, values, revs } of todos) {
    const id = record_id.startsWith("review-") ? record_id.slice(7) : "";
    const link = id && ids.has(id);
    if (link && !values.booking) {
      links.push(record_id);
      changes.push({ record_id, field_id: "booking", expect: { rev: revs.booking ?? 0 },
        value: { entity_id: "bookings", version: { mode: "live_head" }, selector: { kind: "table_record", record_id: id } } });
    }
    if ((link || seeded.has(record_id)) && !values.category) {
      changes.push({ record_id, field_id: "category", value: "booking", expect: { rev: revs.category ?? 0 } });
    }
  }
  return {
    links, changes, order: orders.map(({ record_id, revs }, i) => ({
      record_id, field_id: "order", value: (i + 1).toString(36).padStart(7, "0") + "h", expect: { rev: revs.order ?? 0 },
    })),
  };
}

async function planBookings(
  outline: Wire[], warnings: string[], read: (id: string) => Promise<Wire>, rpc: RPC, head: number, operations: Wire[],
  patch: (id: string, old: Wire, update: Wire) => void,
) {
  const byId = new Map(outline.map(e => [e.entity_id, e]));
  const skip = (why: string) => { warnings.push("page-bookings: " + why + " retained"); };
  const surface = byId.get("page-bookings");
  const folder = byId.get("page-bookings-content");
  const table = byId.get("bookings");
  const tasks = byId.get("todos");
  if (surface?.parent_id !== "surfaces" || surface.kind !== "surface" || surface.content_folder_id !== "page-bookings-content" ||
      folder?.parent_id !== "canvas-content" || folder.surface_id !== surface.entity_id || folder.system !== "surface_content" ||
      !table || table.parent_id !== folder.entity_id || table.type_id !== "buckyos.table-source" ||
      tasks?.parent_id !== "page-prep-content" || tasks.schema_id !== "buckyos.todo@1") {
    return skip("missing or moved sources");
  }
  const orders = await read("bookings");
  if (orders.payload.tree && surface.layout?.mode === "flow" && byId.get("booking-notes-1")?.source_id === "booking-notes" &&
      orders.payload.config?.order_source?.source?.entity_id === "order-sources") return;
  const page = await read("page-bookings");
  const config = page.payload.config ?? {};
  const add = ["booking-notes", "booking-notes-1", "booking-files", "private-files", "order-sources"];
  const accounting = orders.fields.some((f: Wire) => f.field_id === "currency");
  const blocks = oldBlocks.filter(([id]) => accounting || id !== "expenses-1");
  const existing = outline.filter(e => e.parent_id === surface.entity_id);
  if (!equal(surface.layout, { mode: "free" }) || surface.locked || config.layout || config.reading || config.secondary || config.toolbar ||
      existing.length !== blocks.length || blocks.some(([id, placement]) => {
        const block = byId.get(id);
        return !block || block.parent_id !== surface.entity_id || block.locked || block.order_key !== "abcde"[oldBlocks.findIndex(([key]) => key === id)] ||
          !equal(block.placement, placement);
      })) return skip("custom layout or placement");
  if (add.some(id => byId.has(id))) return skip("conflicting ids");
  const templates = new Map<string, Wire>();
  for (const item of upgradeDefinitions()) if (item.op === "entity.create") templates.set(String(item.entity_id), item);
  const create = (id: string) => templates.get(id)!;
  const todos = await read("todos");
  const taskBlock = await read("bookings-todos");
  const list = await read("bookings-1");
  const panel = await read("coverage");
  if (panel.payload.config?.mode !== "orders" || panel.payload.bindings?.bookings?.entity_id !== "bookings" ||
      panel.payload.bindings?.coverage?.entity_id !== "booking-links" || panel.payload.def_ref?.entity_id !== byId.get("organizer")?.def_id ||
      taskBlock.payload.kind !== "todo" || !equal(taskBlock.payload.bindings, { items: { entity_id: "todos" } }) ||
      Object.keys(taskBlock.payload.config ?? {}).length || Object.keys(list.payload).some(k => !["view", "source_ref", "title"].includes(k))) {
    return skip("custom bindings or display");
  }
  for (const [id] of blocks) {
    const expected = create(id).payload.source_ref;
    if (!expected) continue;
    const payload = id === "bookings-1" ? list.payload : (await read(id)).payload;
    const source = payload.source_ref;
    if (payload.view?.type !== "table" || source?.entity_id !== expected.entity_id || source.selector || source.workspace_id ||
        source.version?.mode !== "live_head" || byId.get(source.entity_id)?.parent_id !== folder.entity_id) return skip(id + " changed source");
  }
  const oldConfig = {
    form: "order", forms: [{ id: "order", title: "订单 · Order", fields: ["title", "kind", "date", "service_time", "status", "assignee", "members",
      ...(accounting ? ["currency", "quote", "paid"] : [])] }],
    card: { mode: "summary", style: "compact", title: "title", date: "date", time: "service_time", status: "status", action: "open" },
  };
  if (orders.payload.tree || orders.payload.source || orders.payload.view || !equal(orders.payload.config, oldConfig) ||
      !equal(todos.payload.tree, create("todos").payload.tree) || todos.payload.source) return skip("custom table or display");
  const changes: Wire[] = [];
  for (const [source_id, current, extra] of [
    ["bookings", orders, ["parent", "order", "end_date", "cover", "tips", "billing"]], ["todos", todos, ["booking", "category"]],
  ] as const) {
    for (const field of create(source_id).payload.fields) {
      const { field_id } = field;
      if (source_id === "bookings" ? field_id === "from_quote" : ["request", "item"].includes(field_id)) continue;
      const prior = current.fields.find((f: Wire) => f.field_id === field_id);
      if (!accounting && ["currency", "quote", "paid", "billing"].includes(field_id)) {
        if (prior) return skip("inconsistent accounting fields");
        continue;
      }
      if (extra.some(id => id === field_id)) {
        if (prior) return skip("conflicting field " + source_id + "." + field_id);
        changes.push({ op: "table.add_field", source_id, field });
        continue;
      }
      if (!prior || field.type !== prior.type || field.ref_table !== prior.ref_table || !!field.multiple !== !!prior.multiple) {
        return skip("incompatible field " + source_id + "." + field_id);
      }
      if (source_id !== "bookings" || !field.options) continue;
      let rev = prior.def_rev;
      for (const option of field.options) {
        const old = prior.options.find((o: Wire) => o.option_id === option.option_id);
        const id = option.option_id;
        if (!old) return skip("missing option " + id);
        if (old.color || old.icon || old.label !== id[0].toUpperCase() + id.slice(1).replace(/-/g, " ")) continue;
        changes.push({ op: "table.update_option", source_id, field_id, ...option, expect: { rev } });
        rev = head + 1;
      }
      if (field.default && !prior.default) changes.push({ op: "table.update_field", source_id, field_id,
        changes: { default: field.default }, expect: { rev } });
    }
  }
  const rows = bookingRows(await allRows(rpc, "bookings"), await allRows(rpc, "todos"));
  operations.push(...changes, ...add.map(create));
  if (rows.order.length) operations.push({ op: "table.set_values", source_id: "bookings", values: rows.order });
  if (rows.changes.length) operations.push({ op: "table.set_values", source_id: "todos", values: rows.changes });
  patch("bookings", orders, { tree: create("bookings").payload.tree, config: bookingConfig(accounting) });
  patch("bookings-1", list, { config: create("bookings-1").payload.config });
  const { bindings, config: taskConfig } = create("bookings-todos").payload;
  patch("bookings-todos", taskBlock, { bindings, config: taskConfig });
  patch("page-bookings", page, { layout: { mode: "flow" }, config: {
    ...create("page-bookings").payload.config, ...config, secondary: bookingSecondary.filter(r => accounting || r.entity_id !== "expenses-1"),
  } });
  for (const [entity_id] of blocks) {
    const { placement, order_key } = create(entity_id);
    operations.push({ op: "tree.place", entity_id, placement: placement ?? null, order_key, expect: { rev: byId.get(entity_id)!.struct_rev } });
  }
  return { add, accounting, roots: rows.order.map(r => r.record_id), linked_reviews: rows.links, categories: rows.changes.length - rows.links.length };
}

export function shareUpdate({ payload, key_revs }: Wire, ids: Set<string>): Wire[] {
  if (payload.config?.share_targets || key_revs?.["p:config.share_targets"]) return [];
  const share_targets = shareTargets.filter(t => ids.has(t.target.entity_id));
  return share_targets.length ? [{ op: "entity.set_props", entity_id: "root", key: "config", props: { share_targets }, expect: { share_targets: 0 } }] : [];
}

export async function upgrade(call: RPC, workspace_id: string, confirm?: string): Promise<Wire> {
  const rpc: RPC = (method, params) => call(method, { workspace_id, ...params });
  const { epoch, head_seq, acl_rev, from_template } = await rpc("ws.get_info");
  const stamp = { workspace_id, epoch, head_seq, acl_rev };
  if (from_template && from_template.template_id !== "team-trip") throw Error("Expected a Team trip instance.");
  const outline: Wire[] = (await rpc("doc.outline")).entities;
  const parents = new Map<string, string>(outline.map(e => [e.entity_id, e.parent_id]));
  const ids = new Set(parents.keys());
  const warnings: string[] = [];
  const operations: Wire[] = [];
  const preconditions: Wire[] = [];
  const reads = new Map<string, Wire>();
  async function entity(entity_id: string) {
    if (reads.has(entity_id)) return reads.get(entity_id)!;
    const result = await rpc("doc.read", { entity_id });
    reads.set(entity_id, result);
    preconditions.push({ target: { entity_id }, expect: { rev: result.content_rev } });
    return result;
  }
  const read = async (id: string) => (await entity(id)).content;
  function patch(entity_id: string, old: Wire, update: Wire) {
    const keys = Object.entries(update).filter(([k, v]) => !equal(old.payload[k], v))
      .map(([key, value]) => ({ key, value, expect: { rev: old.key_revs[key] ?? 0 } }));
    if (keys.length) operations.push({ op: "entity.set_keys", entity_id, keys });
  }
  async function pendingPayload(id: string) {
    const old = await read(id);
    const pending = operations.find(o => o.op === "entity.set_keys" && o.entity_id === id);
    const payload = { ...old.payload };
    for (const { key, value } of pending?.keys ?? []) payload[key] = value;
    return { old, pending, payload };
  }
  function amend(id: string, { old, pending, payload }: Awaited<ReturnType<typeof pendingPayload>>, update: Wire) {
    if (Object.entries(update).every(([key, value]) => equal(payload[key], value))) return false;
    if (pending) {
      for (const { key, value } of pending.keys) if (!Object.hasOwn(update, key)) update[key] = value;
      operations.splice(operations.indexOf(pending), 1);
    }
    patch(id, old, update);
    return true;
  }
  async function enablePlaceDetail() {
    if (parents.get("places-map") !== "page-itinerary" || parents.get("trip-bar") !== "page-itinerary") return false;
    const map = await pendingPayload("places-map");
    const bar = await pendingPayload("trip-bar");
    const gallery = parents.get("all-photos") === "page-photos" && (await read("all-photos")).payload;
    const album = gallery?.view?.type === "directory" && gallery.source_ref?.entity_id === "photos-d";
    return amend("places-map", map, placeDetailUpdate(map.payload, bar.payload, album, warnings));
  }
  async function enableCheckin() {
    const schema = (id: string) => outline.find(e => e.entity_id === id)?.schema_id;
    if (schema("places") !== "buckyos.place@1" || schema("footprints") !== "buckyos.footprint@1") return [];
    const updated = [];
    for (const id of ids) {
      if (!["places", "footprints-passport", "footprints-timeline", "page-memory-passport", "overview-table", "page-itinerary",
        "plan-1", "organizer", "trip-bar", "planning", "finish-trip", "prep-orders", "coverage", "page-memory-nav"].includes(id)
        && !/^trip-day-\d+(-nav|-plan)?$/.test(id)) continue;
      const block = await pendingPayload(id);
      const update = id === "places"
        ? { config: { checkin: installedCheckin(outline), ...block.payload.config } }
        : checkinBlock(block.payload);
      if (amend(id, block, update)) updated.push(id);
    }
    return updated;
  }
  const plan = await read("plan");
  const added = [...newTables, ...newBlocks];
  const modern = plan.payload.tree?.order_field === "sort_key" && added.every(id => ids.has(id));
  const page = ids.has(notesWall.parent_id) ? await read(notesWall.parent_id) : null;
  const prefs = ids.has("tips-1") ? await read("tips-1") : null;
  const details = ids.has(notesWall.entity_id) ? new Map() : await noteDetails(rpc, outline);
  const notes = planNotes(outline, page?.payload?.config ?? {}, prefs?.payload?.config ?? {}, warnings, details);
  if (notes) {
    operations.push(notesWall);
    const revs = new Map(outline.map(e => [e.entity_id, e.content_rev]));
    for (const { entity_id, source_id, order_key, slot, rev } of notes.move) {
      for (const id of [entity_id, source_id]) {
        preconditions.push({ target: { entity_id: id }, expect: { rev: revs.get(id) } });
      }
      operations.push({ op: "tree.move", entity_id, new_parent_id: notesWall.entity_id, order_key, slot,
        placement: { x: "auto", y: "auto", w: 176, h: 192 }, expect: { rev } });
    }
    const config = modern ? page.payload.config : blockUpdates(notesWall.parent_id, page.payload,
      upgradeDefinitions().find(op => op.entity_id === notesWall.parent_id)!.payload as Wire).config;
    patch(notesWall.parent_id, page, { config: { ...config, ...notesDefaults } });
  }
  const bookings = await planBookings(outline, warnings, read, rpc, head_seq, operations, patch);
  async function legacyDefinition(definition: string) {
    const version = (await read(definition)).payload.provenance?.version;
    return version && /^0\.1\.(?:\d|[12]\d|3[01])$/.test(version);
  }
  async function enablePreparation(definition: string) {
    if (ids.has("prep_jobs") && (await read("organizer")).payload.bindings?.prep_jobs?.entity_id === "prep_jobs") return [];
    if (!definition || parents.get("organizer") !== "page-prep" || !ids.has("page-prep-content")) {
      warnings.push("page-prep: custom organizer retained");
      return [];
    }
    const collision = preparationIds.find(id => ids.has(id));
    if (collision) throw Error("Conflicting preparation entity: " + collision);
    if (await legacyDefinition(definition)) {
      warnings.push("Upgrade the journey control to 0.1.32 or later and preview again to add preparation.");
      return [];
    }
    setDefinition(definition);
    const definitions: Wire[] = structuredClone(upgradeDefinitions());
    const target = (id: string) => definitions.find(op => op.op === "entity.create" && op.entity_id === id)!.payload;
    if (outline.find(e => e.entity_id === "bookings-1")?.source_id !== "bookings") {
      for (const op of definitions) if (op.payload?.on?.order) delete op.payload.on.order;
    }
    const fields = {
      trip: ["origin", "adoption", "style", "handbook"], places: ["reason", "request", "resources"],
      plan: ["from_draft"], choices: ["from_draft"], bookings: ["from_quote"], todos: ["request", "item"],
    };
    for (const [source_id, names] of Object.entries(fields)) {
      const old = await read(source_id);
      for (const field_id of names) {
        const field = target(source_id).fields.find((f: Wire) => f.field_id === field_id);
        const current = old.fields.find((f: Wire) => f.field_id === field_id);
        if (current && (current.type !== field.type || current.ref_table !== field.ref_table)) throw Error("Incompatible field " + source_id + "." + field_id);
        if (!current && !operations.some(op => op.op === "table.add_field" && op.source_id === source_id && op.field.field_id === field_id)) {
          operations.push({ op: "table.add_field", source_id, field });
        }
      }
    }
    const groups = plan.fields.find((f: Wire) => f.field_id === "group_ids") ??
      operations.find(op => op.source_id === "plan" && op.field?.field_id === "group_ids")?.field;
    const draft = target("draft_plan");
    if (groups?.options) draft.fields.find((f: Wire) => f.field_id === "group_ids").options =
      groups.options.map(({ option_id, label }: Wire) => ({ option_id, label }));
    if (plan.payload.base_date) draft.base_date = plan.payload.base_date;
    const siblings = outline.filter(e => e.parent_id === "page-prep");
    let offset = 1800;
    for (const block of siblings) {
      const p = block.placement ?? (await entity(block.entity_id)).placement;
      if (typeof p?.y === "number" && typeof p.h === "number") offset = Math.max(offset, p.y + p.h);
    }
    offset += 60;
    delete target("research").config.start_on_adoption;
    target("research").config.branch_top = offset + 1150;
    for (const op of definitions) {
      if (!preparationIds.includes(op.entity_id ?? op.source_id)) continue;
      if (op.parent_id === "page-prep-content") op.parent_id = "data";
      if (op.placement) op.placement.y += offset;
      operations.push(op);
    }
    const page = await pendingPayload("page-prep");
    const config = page.payload.config ?? {};
    const params = config.params ?? {};
    for (const entry of params.definitions ?? []) {
      if (prepLayout.params.definitions.some(d => d.id === entry.id && !equal(d, entry))) throw Error("Conflicting surface parameter " + entry.id);
    }
    amend("page-prep", page, { config: { ...config, html_slots: prepLayout.html_slots, params: {
      embedded: true, ...params, definitions: appendMissing(params.definitions ?? [], prepLayout.params.definitions, "id"),
    } } });
    const standard = target("organizer");
    for (const id of ["organizer", "trip-bar", "overview-table"]) {
      const block = await pendingPayload(id);
      if (block.payload.def_ref?.entity_id !== definition) continue;
      const config = { ...block.payload.config };
      if (id === "organizer") Object.assign(config, { agent_tasks: true, branch_top: offset + 1150 });
      if (id === "overview-table") {
        for (const key of ["actions", "toolbar", "visit_fields", "active"]) config[key] ??= standard.config[key];
      }
      const on = { ...standard.on, ...block.payload.on };
      if (!standard.on.order) delete on.order;
      amend(id, block, { config, bindings: { ...standard.bindings, ...block.payload.bindings }, on });
    }
    if (ids.has("prep-photos")) {
      const old = await pendingPayload("prep-photos");
      if (old.payload.title === "共享素材" && old.payload.source_ref?.entity_id === "photos-d") amend("prep-photos", old, { title: "团队照片" });
    }
    if (ids.has("places-1")) {
      const places = await pendingPayload("places-1");
      if (places.payload.source_ref?.entity_id === "places") amend("places-1", places, { config: { ...target("places-1").config, ...places.payload.config } });
    }
    return preparationIds;
  }
  async function submit(message: string, definition: string, preview: Wire) {
    const checkins = await enableCheckin();
    const details = await enablePlaceDetail();
    const preparation = await enablePreparation(definition);
    if (!operations.length) return { ...stamp, status: "already_converted", definition, warnings };
    const request = { protocol_version: "1.3", epoch, idempotency_key: "team-trip-upgrade-" + head_seq + "-" + acl_rev,
      message: message + (notes ? " · Notes wall" : "") + (bookings ? " · Bookings" : "") + (checkins.length ? " · Check-in" : "") + (details ? " · Place details" : ""), operations, preconditions };
    let prepared;
    try {
      prepared = await rpc("doc.prepare", request);
      if (prepared.status !== "ok") throw Error("Conversion refused " + JSON.stringify(prepared));
    } catch (error) {
      const rejectedWall = prepared?.errors?.some((e: Wire) => e.sub_code === "CHILD_NOT_ALLOWED" &&
        operations[e.op_index] === notesWall && e.detail === "buckyos.container cannot be a child of " + notesWall.parent_id);
      if (notes && (rejectedWall || /container kind must be|unknown (?:control|container).*sticky-note-wall/i.test(String(error)))) {
        throw Error("Update AI Workspace for the Notes wall. Existing discussions are still available in Annotations.", { cause: error });
      }
      throw error;
    }
    const digest = prepared.request_digest;
    const latest = await rpc("ws.get_info");
    if (!digest || latest.epoch !== epoch || latest.head_seq !== head_seq || latest.acl_rev !== acl_rev ||
      confirm !== undefined && confirm !== digest) throw Error("Preview changed. Run again without --apply.");
    if (confirm === undefined) {
      return { ...stamp, status: "preview", digest, definition, warnings, ...preview, checkins,
        ...notes, ...(bookings ? { bookings } : {}),
        add: [...preview.add, ...preparation, ...(notes ? [notesWall.entity_id] : []), ...bookings?.add ?? []],
        update: operations.filter(o => o.op === "entity.set_keys" && ids.has(o.entity_id)).map(o => o.entity_id),
        fields: operations.filter(o => o.op === "table.add_field").map(o => o.source_id + "." + o.field.field_id) };
    }
    const result = await rpc("doc.commit", request);
    if (result.status !== "accepted") throw Error("Conversion refused " + JSON.stringify(result));
    return { ...stamp, status: "accepted", commit_id: result.commit_id, head_seq: result.seq, definition, warnings };
  }
  operations.push(...shareUpdate(await read("root"), ids));
  if (modern) {
    const table = await read("overview-table");
    for (const id of Object.keys(photoDefaults) as (keyof typeof photoDefaults)[]) {
      if (!ids.has(id)) {
        warnings.push(`${id}: missing`);
        continue;
      }
      const old = await read(id);
      const config = phonePhotoUpdate(id, parents.get(id), old.payload, warnings);
      if (config) patch(id, old, { config });
    }
    if (table.payload.view?.type === "table") {
      return submit("Team trip · Enable the phone photo album", (await read("organizer")).payload.def_ref?.entity_id, { add: [] });
    }
    const page = await read("page-itinerary");
    const map = await read("places-map");
    const bar = await entity("trip-bar");
    const next = phoneUpdates(table, page, map, bar);
    patch("page-itinerary", page, { config: next.config });
    patch("places-map", map, { config: next.map });
    const place = !equal(next.placement, bar.placement);
    if (place) operations.push({ op: "tree.place", entity_id: "trip-bar", placement: next.placement, expect: { rev: bar.struct_rev } });
    return submit("Team trip · Enable the phone map overview and photo album", next.definition, { add: [], placement: place ? { "trip-bar": next.placement } : {} });
  }
  if (plan.payload.tree || added.some(id => ids.has(id)) ||
    ["parent", "sort_key", "group_ids"].some(id => plan.fields.some((f: Wire) => f.field_id === id))) {
    throw Error("Conflicting tree, field or Block. Inspect this copy before conversion.");
  }
  const organizer = await read("organizer");
  const definition = organizer.payload.def_ref?.entity_id;
  if (!definition) throw Error("Expected a 0.1.12 organizer with an HTML definition.");
  setDefinition(definition);
  const definitions: Wire[] = structuredClone(upgradeDefinitions());
  if (await legacyDefinition(definition)) {
    for (const { payload } of definitions) {
      if (payload?.def_ref?.entity_id !== definition) continue;
      for (const [key, value] of Object.entries(payload.bindings ?? {})) {
        if (preparationIds.includes((value as Wire).entity_id)) delete payload.bindings[key];
      }
      for (const k of ["place", "research", "materials", "tasks", "official"]) delete payload.on[k];
      delete payload.config.agent_tasks;
    }
  }
  const create = (id: string) => structuredClone(definitions.find(op => op.op === "entity.create" && op.entity_id === id)!);
  const acl = await rpc("acl.groups");
  if (!acl.complete) throw Error("Preview with an account that can read all workspace groups.");
  const groups: Group[] = acl.groups;
  const overview = await read("overview-table");
  await read("roster");
  const mapped = mapRows(await allRows(rpc, "plan"), await allRows(rpc, "roster"), groups,
    overview.payload.config?.stop_fields ?? {}, plan.base?.date);

  for (const id of ["trip", "places", "plan"]) {
    const old = id === "plan" ? plan : await read(id);
    const target = create(id).payload;
    if (id === "places") delete target.config.checkin;
    for (const field of target.fields) {
      const { field_id } = field;
      const previous = old.fields.find((f: Wire) => f.field_id === field_id);
      const change = { source_id: id, field_id };
      if (!previous) {
        if (field_id === "group_ids") {
          const used = new Set(mapped.items.flatMap(i => i.next.group_ids ?? []));
          field.options = appendMissing(field.options, groups.filter(g => used.has(g.group_id))
            .map(g => ({ option_id: g.group_id, label: g.group_id })), "option_id");
        }
        const backfill = field.default == null ? {} : { backfill: field.default };
        operations.push({ op: "table.add_field", source_id: id, field, ...backfill });
        continue;
      }
      if (field.type !== previous.type || field.ref_table !== previous.ref_table) throw Error("Incompatible field " + id + "." + field_id);
      let rev = previous.def_rev;
      for (const option of field.options ?? []) {
        const found = previous.options?.find((o: Wire) => o.option_id === option.option_id);
        if (!found) {
          operations.push({ op: "table.add_option", ...change, option, expect: { rev } });
        } else if (field_id === "category" && option.color && !found.color) {
          operations.push({ op: "table.update_option", ...change, option_id: found.option_id, color: option.color, expect: { rev } });
        } else if (field_id === "kind" && found.label === option.option_id[0].toUpperCase() + option.option_id.slice(1)) {
          operations.push({ op: "table.update_option", ...change, option_id: found.option_id, label: option.label, expect: { rev } });
        } else continue;
        rev = head_seq + 1;
      }
      if (field_id === "kind" && !previous.default) {
        operations.push({ op: "table.update_field", ...change, changes: { default: field.default }, expect: { rev } });
      }
    }
    const updates: Wire = {};
    if (target.tree) updates.tree = target.tree;
    if (target.config) updates.config = tableConfig(old.payload.config ?? {}, target.config);
    if (id === "plan") {
      const view = definitions.find(op => op.op === "entity.set_keys" && op.entity_id === id)!.keys[0].value;
      updates.view = { ...old.payload.view, tables: { ...old.payload.view?.tables, ...view.tables },
        columns: { ...old.payload.view?.columns, ...view.columns } };
    }
    patch(id, old, updates);
  }
  if (mapped.changes.length) operations.push({ op: "table.set_values", source_id: "plan", values: mapped.changes });

  // These tables are shared by several existing Blocks. Keep them in Data so
  // no newly created Block owns and cascades their deletion during doc.undo.
  operations.push(...newTables.map(id => ({ ...create(id), parent_id: "data" })));
  const all = definitions.find(op => op.op === "table.insert_records" && op.source_id === "trip_routes")!;
  operations.push({ ...all, records: [...all.records, ...mapped.routes] });
  operations.push(...newBlocks.map(create));

  for (const id of ids) {
    if (id === "page-bookings" || id === "coverage" && !bookings) continue;
    let from = id;
    if (/^trip-day-\d+$/.test(id)) from = "page-itinerary";
    else if (id === "page-memory") from = "page-prep";
    else if (/^trip-day-\d+-plan$/.test(id)) from = "overview-table";
    else if (/^(trip-day-\d+|page-memory)-nav$/.test(id)) from = "organizer";
    else if (/^(trip-day-\d+-photos|page-memory-highlights)$/.test(id)) from = "all-photos";
    else if (!existing.includes(id)) continue;
    const old = id === "organizer" ? organizer : id === "overview-table" ? overview : await read(id);
    const target = create(from).payload;
    if (Object.hasOwn(photoDefaults, id)) {
      const config = phonePhotoUpdate(id as keyof typeof photoDefaults, parents.get(id), old.payload, warnings);
      if (!config) continue;
      if (id === "page-photos") target.config.extend_to_edges = config.extend_to_edges;
      else target.config = { ...target.config, ...config };
      if (target.bindings) target.bindings = { ...target.bindings, ...old.payload.bindings };
    }
    if (from === "page-prep") {
      delete target.config.visible_when_populated;
      delete target.config.params;
    }
    if (id === "organizer") delete target.config.start_on_adoption;
    if (from === "page-itinerary" && id !== from) delete target.config.params;
    if (target.def_ref && old.payload.def_ref?.entity_id !== definition) throw Error("Custom HTML definition on " + id);
    if (target.source_ref && target.source_ref.entity_id !== old.payload.source_ref?.entity_id) {
      throw Error("Unexpected source on " + id);
    }
    if (from === "all-photos" && id !== from) target.config = { item_fields: target.config.item_fields };
    if (target.config?.tree_date_field && old.payload.group) {
      operations.push({ op: "entity.unset_keys", entity_id: id, keys: [{ key: "group", expect: { rev: old.key_revs.group } }] });
    }
    patch(id, old, blockUpdates(id, old.payload, target));
  }

  return submit("Team trip 0.1.12 · Convert activities and saved routes", definition, {
    add: added, items: mapped.items, routes: mapped.routes, check_shared: mapped.shared,
  });
}

const usage = "AIWS_TOKEN=… deno run --allow-env=AIWS_TOKEN --allow-net upgrade.ts --endpoint <https://host/kapi/aiworkspace> --workspace <id> [--apply <preview digest>]";
if (import.meta.main) {
  if (Deno.args.includes("--help")) console.log(usage);
  else {
    const args = new Map<string, string>();
    for (let i = 0; i < Deno.args.length; i += 2) {
      const [key, value] = Deno.args.slice(i, i + 2);
      if (!value || args.has(key) || !["--workspace", "--endpoint", "--apply"].includes(key)) throw Error(usage);
      args.set(key, value);
    }
    const token = Deno.env.get("AIWS_TOKEN"), endpoint = args.get("--endpoint"), id = args.get("--workspace");
    if (!token || !endpoint || !id) throw Error(usage);
    console.log(JSON.stringify(await upgrade(connect(endpoint, token), id, args.get("--apply")), null, 2));
  }
}
