// The source of the `team-trip` package (notepads/aiws-scene-template-schema-todo.md §3.10, S15; directory control TODO
// C16): one scene template, `team-trip`, built as five canvases in a standalone aiworkspace and exported with
// `ext.export_template` into aiws-manifest.json and templates/team-trip/ beside this file. Change it here, run it again
// and commit what it writes; when the template changed it raises the patch version in app.json (a library refuses other
// content at a version it holds). The build packs this folder as aiws-packages/team-trip-<version>.pikg
// (src/tools/finish_agent_tools_copy.py) and every owner's library gets it preinstalled.
//
//   deno run -A make.ts [--bin <aiworkspace>]    the binary: --bin, $AIWS_BIN, else src/target/debug/aiworkspace
//
import { tripArt } from "./art.ts";

const HERE = new URL("./", import.meta.url);
const at = (path: string) => new URL(path, HERE);

const SCHEMA = "https://ndn.buckyos.org/schemas/team-trip/v0.json";
const TEMPLATE = {
  id: "team-trip",
  title: "Team trip",
  description: "Start with a destination and companions. Prepare the trip, follow a shared itinerary and map, check bookings, discuss plans in Notes and share photos. Add Day pages and a memory board when ready.",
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
      { title: "Destination and optional dates", description: "You can set Day 0 later in Prepare.", fields: ["/destination", "/dates"] },
      { title: "Who goes", description: "People with a BuckyOS account join the companions group; the others are only listed.", fields: ["/members"] },
      { title: "Team tips", description: "Diets, mobility and anything else the plans should keep in mind.", fields: ["/notes"] },
      { title: "Where we stay", fields: ["/lodging"] },
    ],
  },
  bindings: [
    { from: "/members", to: "group", group: COMPANIONS },
    { from: "/members", to: "table", table: "roster", fields: { title: "/name", user_id: "/user_id", did: "/did" } },
    { from: "/lodging", to: "table", table: "places", fields: { title: "/name", address: "/address", lat: "/geo/lat", lon: "/geo/lon", category: { const: "lodging" } } },
    { from: "/notes", to: "table", table: "tips", fields: { who: "/member", kind: "/kind", text: "/text" } },
  ],
};

type Op = Record<string, unknown>;
type Field = Record<string, unknown>;
const opt = (ids: string[]) => ids.map((id) => ({ option_id: id, label: id[0].toUpperCase() + id.slice(1).replace(/-/g, " ") }));

// the standard tables' fields (schemas/standard-tables.md; websdk aiws_schedule.ts todoFields / calendarFields / placeFields)
const FOOTPRINTS: Field[] = [
  ...["title", "place_name", "occurred_at", "kind", "added_by", "actor", "attribution", "visit_id", "footprint_id"].map((field_id) => ({
    field_id, name: field_id.replaceAll("_", " "), type: "text", required: true,
    ...(field_id === "occurred_at" ? { type: "datetime" } : {}),
    ...(field_id === "kind" ? { type: "select", options: opt(["arrive", "leave", "checkin"]) } : {}),
    ...(field_id === "attribution" ? { type: "select", options: opt(["self", "signed", "unverified"]) } : {}),
    ...(field_id === "added_by" ? { submitter: true, once: false } : {}),
  })),
  ...["tz", "with_names", "note", "stamp", "attachments"].map((field_id) => ({ field_id, name: field_id.replaceAll("_", " "), type: field_id === "attachments" ? "json" : "text" })),
  { field_id: "place", name: "Place", type: "object_ref", ref_purpose: "record", ref_table: "places" },
  { field_id: "item", name: "Itinerary", type: "object_ref", ref_purpose: "record", ref_table: "plan" },
];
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
  { field_id: "status", name: "Status", type: "select", required: true, default: "todo", options: opt(["todo", "doing", "done", "skipped"]).map((o, i) => ({ ...o, color: ["blue","amber","green","gray"][i] })) },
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
const ref = (entity_id: string) => ({ entity_id });
const relation = (field_id: string, name: string, ref_table: string) => ({
  field_id, name, type: "object_ref", ref_purpose: "record", ref_table, nullable: true,
});
const cols = (...names: string[]) => names.map((field_id) => ({ field_id, name: field_id.replaceAll("_", " "), type: "text", nullable: true }));
const amount = (field_id: string) => ({ field_id, name: field_id.replaceAll("_", " "), type: "number", nullable: true });
const select = (field_id: string, ids: string[]) => ({ field_id, name: field_id, type: "select", nullable: true, options: opt(ids) });
const people = (field_id: string) => ({ field_id, name: field_id, type: "person", multiple: true, nullable: true });
const TITLE = { field_id: "title", name: "Title", type: "text", required: true };
const TZ = "Asia/Tokyo";
const BASE = { ref: { ...ref("trip"), selector: { kind: "table_cell", record_id: "summary", field_id: "start_date" } }, tz: TZ };
const PERIODS = ["morning", "noon", "afternoon", "evening", "night"];
const PLAN = [
  TITLE, { field_id: "date", name: "Day", type: "date", nullable: true },
  { ...select("period", PERIODS), options: opt(PERIODS).map((o, i) => ({ ...o, label: ["上午", "中午", "下午", "傍晚", "夜间"][i] + " · " + o.label })) }, ...cols("time"), amount("duration_min"),
  relation("place", "Place", "places"), ...cols("location_text", "group", "route"),
  { ...select("audience", ["all", "members", "pending"]), default: "all" }, people("members"), ...cols("member_names"),
  relation("choice", "Alternatives", "choices"), amount("order"),
  select("kind", ["visit", "meal", "lodging", "transport", "meeting", "other"]),
  { field_id: "needs_booking", name: "Needs booking", type: "boolean", nullable: true },
  select("charge", ["unknown", "free", "paid"]), ...cols("method", "note", "start_tz", "end_tz", "transfer"),
  relation("origin", "Origin", "places"), relation("destination", "Destination", "places"),
  { field_id: "materials", name: "Materials", type: "object_ref", nullable: true },
];
const BOOKINGS = [
  TITLE, select("kind", ["lodging", "transport", "ticket", "restaurant", "other"]),
  { field_id: "date", name: "Service date", type: "date", nullable: true },
  ...cols("service_time"), select("status", ["to-book", "partial", "booked", "cancelled", "review"]),
  people("assignee"), people("members"), ...cols("member_names", "currency"), amount("quote"), amount("paid"),
];
const LINKS = [TITLE, relation("item", "Plan", "plan"), relation("booking", "Order", "bookings"), ...cols("confirmed_version"), amount("nights")];
const EXPENSES = [TITLE, ...cols("currency"), amount("budget"), amount("paid"), relation("booking", "Order", "bookings")];
const PREP = "page-prep", OVERVIEW = "page-itinerary", ORDERS = "page-bookings", NOTES = "page-tips", PHOTOS = "page-photos";
const PAGES = [
  { id: PREP, title: "筹备 · Prepare" }, { id: OVERVIEW, title: "行程 Overview" },
  { id: ORDERS, title: "预订 · Bookings" }, { id: NOTES, title: "Notes" }, { id: PHOTOS, title: "照片 · Photos" },
];
const navigation = [
  { ...ref(OVERVIEW), icon: "itinerary" }, { ...ref(OVERVIEW), icon: "route", target: ref("places-map") },
  { ...ref(ORDERS), icon: "bookings" }, { ...ref(NOTES), icon: "notes" }, { ...ref(PHOTOS), icon: "photos" },
];
const schedule = {
  group: { field: "group", common: "共同" }, fields: { route: "route" },
  summary: { ...ref("trip"), record_id: "summary" }, stops: ref("plan"), choices: ref("choices"), places: ref("places"),
  map: ref("places-map"), table: ref("overview-table"), album: ref("photos"), photos: ref("photos-d"), footprints: ref("footprints"),
};
const trip = {
  ...schedule, group_field: "group", common_group: "共同", overview: ref(OVERVIEW), notes: ref(NOTES), orders: ref("bookings-1"), photos: ref("photos-d"),
  stamps: ref("stamps-d"), footprints: ref("footprints"), todos: ref("todos"), events: ref("itinerary-events"),
  bookings: ref("bookings"), coverage: ref("booking-links"), expenses: ref("expenses"), album: ref("photos"), roster: ref("roster"),
  finish: { ...ref("todos"), record_id: "memory" }, day_prefix: "trip-day-", memory: ref("page-memory"),
};
const toolbar = { zones: { quick: { items: [
  { action: "upload", target: ref("photos-d") }, { action: "footprint", target: ref("footprints") }, { action: "note", target: ref(NOTES) },
] } } };
const content = (page: string) => `${page}-content`;
const table = (id: string, page: string, order: string, name: string, fields: Field[], schema?: string): Op => ({
  op: "entity.create", entity_id: id, type_id: "buckyos.table-source", parent_id: content(page), order_key: order, name,
  ...(schema ? { schema_id: schema } : {}), payload: { title_field_id: fields[0].field_id, fields,
    ...(["plan", "todos", "itinerary-events"].includes(id) ? { base_date: BASE } : {}),
    ...(id === "todos" ? { tree: { parent_field: "parent", order_field: "order" } } : {}),
  },
});
const box = (x: number, y: number, w: number, h: number, fill?: string) => ({
  x, y, w, h, ...(fill ? { viewport: { anchor: "top-left", device: "phone", w, h, fill } } : {}),
});
const cell = (id: string, page: string, order: string, source: string, title: string, placement?: Op, extra: Op = {}, type = "table"): Op => ({
  op: "entity.create", entity_id: id, type_id: "buckyos.cell", parent_id: page, order_key: order, placement,
  payload: { view: { type }, source_ref: ref(source), title, ...extra },
});
const control = (id: string, page: string, order: string, kind: string, title: string, placement: Op, bindings: Op, config: Op = {}): Op => ({
  op: "entity.create", entity_id: id, type_id: "buckyos.container", parent_id: page, order_key: order, placement,
  payload: { kind, layout: { mode: "data" }, title, bindings, config },
});
const panel = (id: string, page: string, order: string, title: string, placement: Op, config: Op): Op[] => [
  { op: "entity.create", entity_id: id + "-d", type_id: "buckyos.richtext", parent_id: content(page), order_key: order, name: title,
    payload: { content: { type: "doc", content: [{ type: "paragraph", attrs: { block_id: id }, content: [{ type: "text", text: title }] }] } } },
  cell(id, page, order, id + "-d", title, placement, { config, bindings: { trip: ref("trip"), stops: ref("plan"), places: ref("places"), choices: ref("choices") } }, "richtext"),
];
const wish = (id: string, order: string, title: string, prompt: string, inputs: string[], x: number): Op[] => [
  { op: "entity.create", entity_id: id + "-w", type_id: "buckyos.wish", parent_id: content(PREP), order_key: order, name: title,
    payload: { title, prompt, executor: "xllm", output_mode: "overwrite", inputs: inputs.map((entity_id) => ({ entity_id, version: { mode: "follow" } })),
      output: { container_id: content(PREP), surface_id: PREP, name: title } } },
  cell(id, PREP, order, id + "-w", title, box(x, 1480, 520, 300), {}, "wish"),
];
const tasks = [
  ["tickets", "买票"], ["assign", "确定经办人", "tickets"], ["check", "核对成员", "tickets"], ["compare", "比价", "tickets"],
  ["pay", "付款前确认", "tickets"], ["proof", "私下保存凭证，仅记录核对进度", "tickets"],
  ["hotel", "订房"], ["stay", "核对日期", "hotel"], ["count", "核对人数", "hotel"], ["rooms", "选房间", "hotel"],
  ["result", "确认订房结果", "hotel"], ["departure", "手动设置出发日 D0"], ["review", "复核预订与行程"],
  ["collect", "整理照片和视频"], ["memory", "完成旅行回忆页"],
].map(([record_id, title, parent], i) => ({ record_id, values: {
  title, status: "todo", order: String.fromCharCode(98 + i),
  ...(record_id === "review" ? { due: "D-3" } : {}),
  ...(parent ? { parent: { ...ref("todos"), version: { mode: "live_head" }, selector: { kind: "table_record", record_id: parent } } } : {}),
} }));
const media = { footprints: ref("footprints"), items: ref("plan"), places: ref("places") };
const album = { layout: "photos", accept: "media", group: "day", sort: "captured", tz: TZ,
  base_date: { ...ref("trip"), record_id: "summary", field_id: "start_date" } };
function reading(id: string) {
  const split = (a: string, b: string) => ({ layout: "split", items: [ref(a), ref(b)] });
  const nav = navigation;
  switch (id) {
    case OVERVIEW:
      return { nav, header: { summary: schedule.summary, roster: trip.roster },
        regions: [{ items: [ref("trip-bar")] }, split("overview-table", "places-map")] };
    case ORDERS:
      return { nav, regions: [split("coverage", "bookings-1"), split("bookings-todos", "expenses-1")] };
    case PHOTOS:
      return { nav, header: { title: "照片 · Photos" }, regions: [split("photos", "footprints-passport"), split("all-photos", "footprints-timeline")] };
    default: return { nav };
  }
}
function operations(theme: Op, assets: Op[]): Op[] {
  const pages: Op[] = PAGES.flatMap((p, i) => [
    { op: "entity.create", entity_id: content(p.id), type_id: "buckyos.container", parent_id: "canvas-content", order_key: String.fromCharCode(98 + i),
      payload: { kind: "folder", title: p.title, system: "surface_content", surface_id: p.id } },
    { op: "entity.create", entity_id: p.id, type_id: "buckyos.container", parent_id: "surfaces", order_key: String.fromCharCode(98 + i),
      payload: { kind: "surface", layout: { mode: p.id === NOTES ? "flow" : "free" }, title: p.title, content_folder_id: content(p.id),
        config: { trip, interactive: true, reading: reading(p.id),
          ...(p.id === NOTES ? { theme: { creators: true } } : {}),
          ...(p.id === OVERVIEW ? { params: { day: "all", member: "", group: "", route: "", tag: "", schedule }, toolbar } : {}) } } },
  ]);
  return [
    { op: "entity.create", entity_id: "trip-art", type_id: "buckyos.container", parent_id: "data", order_key: "t",
      name: "Travel illustrations", payload: { kind: "folder", title: "Travel illustrations" } },
    ...assets,
    ...pages,
    { op: "entity.set_props", entity_id: "root", key: "config", props: { record_selection: { members: ref("plan"), groups: ref("choices"), group_field: "choice", selected_field: "selected" }, default_surface: OVERVIEW, tags: ["旅游"],
      theme: { ...theme, note_look: "sand", styles: { sand: { for: "note", title: "旅途 · Travel", background: "#fff6d8", color: "#3a3000" } } } } },
    table("trip", PREP, "b", "Trip summary", [...TRIP, ...cols("timezone")]),
    { op: "table.insert_records", source_id: "trip", records: [{ record_id: "summary", values: {
      title: "Trip to {{data:/destination/name}}", destination: "{{data:/destination/name}}", start_date: "{{data:/dates/start_date}}", end_date: "{{data:/dates/end_date}}", timezone: TZ } }] },
    table("roster", PREP, "c", "Travellers", [TITLE, ...cols("user_id", "did")]),
    table("places", PREP, "d", "Places", [...PLACE, ...cols("tags")], "buckyos.place@1"),
    table("choices", PREP, "e", "Alternatives", [TITLE]),
    table("plan", PREP, "f", "Plan", PLAN),
    { op: "table.add_field", source_id: "choices", field: relation("selected", "Selected plan", "plan") },
    table("itinerary-events", PREP, "g", "Independent events", CALENDAR, "buckyos.calendar@1"),
    table("todos", PREP, "h", "Travel tasks", [...TODO, relation("parent", "Parent", "todos"), people("assignee")], "buckyos.todo@1"),
    { op: "table.insert_records", source_id: "todos", records: tasks },
    table("bookings", ORDERS, "b", "Bookings", BOOKINGS),
    table("booking-links", ORDERS, "c", "Booking coverage", LINKS),
    table("expenses", ORDERS, "d", "Expenses", EXPENSES),
    table("tips", NOTES, "b", "Team tips", TIPS),
    table("footprints", PHOTOS, "b", "Footprints", FOOTPRINTS, "buckyos.footprint@1"),
    ...["photos", "stamps"].map((id, i) => ({ op: "entity.create", entity_id: id + "-d", type_id: "buckyos.dir", parent_id: content(PHOTOS),
      order_key: i ? "y" : "z", name: i ? "Trip stamps" : "Photos", payload: { members: {}, ...(i ? { meta: { footprint_stamps: true } } : {}) } })),
    ...panel("organizer", PREP, "a", "旅行设置 · Day · Agent", box(0, 0, 560, 320), { trip_panel: "prepare" }),
    cell("trip-1", PREP, "b", "trip", "{{data:/destination/name}}", box(580, 0, 600, 150), { fields: [{ field_id: "destination" }] }),
    cell("roster-1", PREP, "c", "roster", "同行者", box(580, 170, 600, 150)),
    cell("plan-1", PREP, "d", "plan", "Plan · 行程", box(0, 340, 1180, 540), { config: { stop_order: true }, bindings: { footprints: ref("footprints") } }),
    cell("places-1", PREP, "e", "places", "地点 · Places", box(1200, 0, 640, 440)),
    cell("choices-1", PREP, "f", "choices", "候选 · Alternatives", box(1200, 460, 640, 220)),
    control("todos-1", PREP, "g", "todo", "行前与收尾", box(0, 900, 560, 560), { items: ref("todos") }),
    control("itinerary-1", PREP, "h", "calendar", "日历", box(580, 900, 900, 560), {
      events: [ref("itinerary-events")], todo: [ref("todos")], plans: [ref("plan")], choices: [ref("choices")], footprints: ref("footprints"),
    }, { plan_fields: { title: "title", date: "date", time: "time", period: "period", duration_min: "duration_min", timezone: "start_tz", choice: "choice", selected: "selected" } }),
    ...panel("finish-trip", PREP, "i", "完成旅行回忆页", box(1200, 700, 640, 180), { trip_panel: "finish" }),
    ...panel("prep-orders", PREP, "j", "预订缺口与费用", box(1500, 900, 520, 560), { trip_panel: "orders" }),
    ...wish("itinerary-wish", "k", "行程建议", "参考团队偏好和酒店，建议三条分组路线、两家备选午餐和全团集合点。保留现有行程，未核实位置只写文字。", ["trip", "tips", "places", "plan"], 0),
    ...wish("places-wish", "l", "餐厅建议", "根据团队饮食偏好，推荐行程附近餐厅并说明理由和地址，需要核实的信息单列。", ["trip", "tips", "places"], 540),
    ...wish("bookings-wish", "m", "核对清单", "按负责人列出仍需办理的行程和未覆盖人数，只列核对状态，不提供票据或个人信息。", ["trip", "plan", "bookings", "booking-links"], 1080),
    cell("prep-photos", PREP, "n", "photos-d", "共享素材", box(1640, 1480, 380, 300), { config: album, bindings: media }, "directory"),
    control("places-map", OVERVIEW, "b", "map", "行程地图", box(0, 0, 828, 650, "primary"), {
      places: [ref("places")], stops: ref("plan"), choices: ref("choices"), footprints: ref("footprints"),
    }),
    cell("overview-table", OVERVIEW, "c", "plan", "Plan", box(842, 0, 482, 650, "alternate"), {
      bindings: { footprints: ref("footprints"), photos: ref("photos-d"), places: ref("places") },
      config: { surface_params: true, card: {
        mode: "grouped", title: "title", date: "date", time: "time", period: "period", summary: "note", place: "place", location: "location_text",
        group: schedule.group.field, common: schedule.group.common, action: "open",
      } },
      fields: Object.entries({ title: 130, date: 108, time: 72, period: 116, place: 128, group: 84, route: 76, location_text: 142, note: 160 }).map(([field_id, width]) => ({ field_id, width })),
    }),
    ...panel("trip-bar", OVERVIEW, "a", "行程查看条", { viewport: { anchor: "top-left", w: 750, h: 68, role: "toolbar",
      phone: { anchor: "bottom-left", dx: 8, dy: 8, w: 290, h: 62 } } }, { trip_bar: true }),
    ...panel("coverage", ORDERS, "a", "预订缺口与费用", box(0, 0, 510, 760), { trip_panel: "orders" }),
    cell("bookings-1", ORDERS, "b", "bookings", "订单 · 仅填办理进度", box(530, 0, 850, 370, "primary"), {
      config: { card: { mode: "summary", title: "title", date: "date", time: "service_time", status: "status", action: "open" } },
    }),
    cell("coverage-1", ORDERS, "c", "booking-links", "行程与订单", box(530, 390, 850, 370)),
    cell("expenses-1", ORDERS, "d", "expenses", "预算与实际", box(530, 780, 850, 460)),
    control("bookings-todos", ORDERS, "e", "todo", "待办 · Tasks", box(0, 780, 510, 460), { items: ref("todos") }),
    cell("tips-1", NOTES, "b", "tips", "团队偏好 · Tips", undefined, {
      config: { layout: "cards", card: { mode: "summary", title: "who", status: "kind", summary: "text" } },
    }),
    cell("photos", PHOTOS, "b", "photos-d", "精选照片", box(0, 0, 870, 620, "primary"), {
      bindings: media, config: { ...album, wall: true, mode: "wall", wall_group: "place", wall_groups: { mexico: "day", kyoto: "place" }, target: 3, preset: "everyone",
        presets: [{ id: "everyone", name: "Everyone" }, { id: "mine", name: "My uploads", filter: { op: "cmp", field_id: "added_by", operator: "eq", value: { $viewer: true } } }] },
    }, "directory"),
    cell("all-photos", PHOTOS, "c", "photos-d", "全部照片和视频", box(0, 640, 870, 460, "alternate"), { bindings: media, config: album }, "directory"),
    cell("stamps", PHOTOS, "d", "stamps-d", "章库", box(890, 840, 500, 260), { config: { accept: "media", layout: "photos" } }, "directory"),
    ...["passport", "timeline"].map((style, i) => cell("footprints-" + style, PHOTOS, i ? "f" : "e", "footprints", i ? "时间线" : "旅行护照", box(890, i * 420, 500, 400, "alternate"), {
      bindings: { photos: ref("photos-d"), stamps: ref("stamps-d") }, config: { layout: "cards", item_style: "footprint." + style }, sorts: [{ field_id: "occurred_at", direction: "asc" }],
    })),
  ];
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

async function exportTemplate(base: string, nfs: string) {
  const ws = String((await rpc(base, "ws.create", { title: TEMPLATE.title })).workspace_id);
  const info = await rpc(base, "ws.get_info", { workspace_id: ws });
  const { images, art, palettes } = await tripArt();
  const assets: Op[] = [];
  const bucket_id = "user/aiworkspace/author/assets";
  for (const [id, { bytes, width, height }] of images) {
    const key = `upload/${id}.webp`;
    const response = await fetch(`${nfs}/bucket/v1/${bucket_id}/${key}`, { method: "PUT", body: bytes.slice() });
    if (!response.ok) throw new Error(`${id}: ${await response.text()}`);
    const { obj_id } = await response.json();
    const imported = await rpc(base, "asset.import_object", { workspace_id: ws, bucket_id, key });
    if (!obj_id || imported.object_id !== obj_id || imported.media_type !== "image/webp" || imported.size !== bytes.length) throw new Error(`${id}: import failed`);
    assets.push({ op: "entity.create", entity_id: id, type_id: "buckyos.asset-ref", name: id, parent_id: "trip-art",
      order_key: String.fromCharCode(98 + assets.length), payload: { object_id: obj_id, file_name: id + ".webp", image: { width, height } } });
  }
  await rpc(base, "doc.commit", { protocol_version: "1.3", workspace_id: ws, epoch: info.epoch, idempotency_key: crypto.randomUUID(), message: `template ${TEMPLATE.id}`, operations: operations({ variant: "plain", art, palettes }, assets) });
  // the permission design: the companions group over the whole workspace, less on the photo directories
  await rpc(base, "acl.set_group", { workspace_id: ws, group_id: COMPANIONS, title: "Companions", description: "The people who go on the trip" });
  await rpc(base, "acl.set", { workspace_id: ws, changes: [
    { subject: `@${COMPANIONS}`, resource: "/", allow: EVERYWHERE },
    { subject: `@${COMPANIONS}`, resource: "photos-d", ...ON_PHOTOS },
    { subject: `@${COMPANIONS}`, resource: "footprints", allow: ["read", "append", "comment"], deny: ["update", "delete", "structure", "export"] },
    { subject: `@${COMPANIONS}`, resource: "trip-art", allow: ["read", "export"], deny: ["append", "update", "delete", "structure"] },
    { subject: `@${COMPANIONS}`, resource: "stamps-d", allow: ["read", "export"], deny: ["append", "update", "delete", "structure"] },
  ] });
  const r = await rpc(base, "ext.export_template", { workspace_id: ws, surfaces: PAGES.map((p) => p.id), data: ["trip-art"], template: { ...TEMPLATE, data: DATA } });
  const ids = r.controls as string[];
  const files = new Map<string, Uint8Array>();
  for (const f of r.files as { path: string; base64: string }[]) files.set(f.path, Uint8Array.from(atob(f.base64), (c) => c.charCodeAt(0)));
  if (![...files.keys()].includes(`templates/${TEMPLATE.id}/permissions.json`)) throw new Error("the export carries no permission design");
  const manifest = { manifest_version: 7, purpose: "aiws", host_api: {}, controls: [] as Op[], workspace_templates: [r.template as Op] };
  if (ids.length) {
    const exported = await rpc(base, "ext.export", { workspace_id: ws, entity_ids: ids, purpose: "package" });
    const definitions = exported.manifest as { controls: Op[]; host_api: Op };
    manifest.controls = definitions.controls;
    manifest.host_api = definitions.host_api;
    for (const file of exported.files as { path: string; size: number; obj_id?: string; text?: string }[]) {
      if (!file.path.startsWith("controls/") || files.has(file.path)) throw new Error(file.path);
      let bytes: Uint8Array;
      if (file.text !== undefined) bytes = new TextEncoder().encode(file.text);
      else {
        const response = await fetch(`${base}/asset/${ws}/${encodeURIComponent(file.obj_id!)}`, { headers: { authorization: "Bearer tok-author" } });
        if (!response.ok) throw new Error(`${file.path} · ${response.status}`);
        bytes = new Uint8Array(await response.arrayBuffer());
      }
      if (bytes.length !== file.size) throw new Error(file.path);
      files.set(file.path, bytes);
    }
  }
  for (const path of files.keys()) {
    if (path.split("/").some(part => !part || part === "." || part === ".." || /[%?#\\]/.test(part))) throw new Error(path);
  }
  return { manifest, files };
}

function port() {
  const listener = Deno.listen({ hostname: "127.0.0.1", port: 0 });
  const port = (listener.addr as Deno.NetAddr).port;
  listener.close();
  return port;
}

async function waitFor(url: string, bin: string) {
  for (let i = 0; i < 300; i++) {
    try {
      const response = await fetch(url);
      await response.body?.cancel();
      if (response.ok || response.status === 404) return;
    } catch {}
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`${bin} did not start`);
}

async function main() {
  const bin = flag("--bin") ?? Deno.env.get("AIWS_BIN") ?? at("../../../../target/debug/aiworkspace").pathname;
  const nfsBin = flag("--nfs-bin") ?? Deno.env.get("NFS_BIN") ?? at("../../../../target/debug/nfs_server").pathname;
  const tmp = await Deno.makeTempDir({ prefix: "team-trip-make-" });
  const servers: Deno.ChildProcess[] = [];
  try {
    const nfsAddress = `127.0.0.1:${port()}`;
    const nfs = `http://${nfsAddress}`;
    const store = `${tmp}/named-store`;
    const bucket = { kind: "data", data_policy: "app_data", scope: "user" };
    await Deno.mkdir(`${tmp}/home`);
    await Deno.writeTextFile(`${tmp}/tokens.json`, JSON.stringify({ tokens: { "tok-author": { principal: "author" } } }));
    await Deno.writeTextFile(`${tmp}/named-store.json`, JSON.stringify({ stores: [{ path: store }] }));
    await Deno.writeTextFile(`${tmp}/buckets.json`, JSON.stringify({ aiworkspace: { storage_quota_mib: 16384,
      buckets: { assets: bucket, objects: bucket, library: bucket, exports: { ...bucket, data_policy: "temp", default_ttl_days: 7 } },
    } }));
    servers.push(new Deno.Command(nfsBin, {
      args: ["--data-dir", `${tmp}/nfs`, "--export", `home=${tmp}/home`, "--named-store", store,
        "--bucket-specs", `${tmp}/buckets.json`, "--listen", nfsAddress, "--log-level", "warn"],
      stdout: "null",
    }).spawn());
    await waitFor(nfs + "/", nfsBin);
    const address = `127.0.0.1:${port()}`;
    const base = `http://${address}/kapi/aiworkspace`;
    servers.push(new Deno.Command(bin, {
      args: ["--data-dir", `${tmp}/data`, "--listen", address, "--auth-file", `${tmp}/tokens.json`,
        "--nfs-server", nfs, "--named-store-config", `${tmp}/named-store.json`, "--log-level", "warn"],
      env: { AIWS_MEDIA_PORT: "off" },
      stdout: "null",
    }).spawn());
    await waitFor(`${base}/healthz`, bin);
    const { manifest, files } = await exportTemplate(base, nfs);
    const [item] = manifest.workspace_templates;
    const manifestPath = at("aiws-manifest.json");
    const before = await Deno.readTextFile(manifestPath).then((s) => JSON.parse(s), () => null);
    await Deno.remove(at("templates/"), { recursive: true }).catch(() => undefined);
    for (const [path, bytes] of files) {
      await Deno.mkdir(at(path.slice(0, path.lastIndexOf("/") + 1)), { recursive: true });
      await Deno.writeFile(at(path), bytes);
    }
    await Deno.writeTextFile(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`);
    const appPath = at("app.json");
    const app = JSON.parse(await Deno.readTextFile(appPath));
    if (before !== null && JSON.stringify(before) !== JSON.stringify(manifest)) {
      const [major, minor, patch] = String(app.version).split(".").map(Number);
      app.version = `${major}.${minor}.${patch + 1}`;
      await Deno.writeTextFile(appPath, `${JSON.stringify(app, null, 2)}\n`);
    }
    console.log(JSON.stringify({ version: app.version, template: { id: item.id, digest: item.digest } }));
  } finally {
    for (const server of servers.reverse()) {
      try { server.kill("SIGKILL"); } catch {}
      await server.status;
    }
    await Deno.remove(tmp, { recursive: true }).catch(() => undefined);
  }
}

if (import.meta.main) await main();
