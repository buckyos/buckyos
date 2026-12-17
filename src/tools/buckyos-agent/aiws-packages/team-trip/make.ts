// The source of the `team-trip` package (notepads/aiws-scene-template-schema-todo.md §3.10, S15; directory control TODO
// C16): one scene template, `team-trip`, built as five canvases in a standalone aiworkspace and exported with
// `ext.export_template` into aiws-manifest.json and templates/team-trip/ beside this file. Change it here, run it again
// and commit what it writes; when the template changed it raises the patch version in app.json (a library refuses other
// content at a version it holds). The build packs this folder as aiws-packages/team-trip-<version>.pikg
// (src/tools/finish_agent_tools_copy.py) and every owner's library gets it preinstalled.
//
//   deno run -A make.ts [--bin <aiworkspace>]    the binary: --bin, $AIWS_BIN, else src/target/debug/aiworkspace
//
import { isSubactivity, mapVisits } from "../../../../frame/aiworkspace/controls/map.ts";
import { fileURLToPath } from "node:url";
import { active, byDate, params, filter, mapConfig, tableConfig, stopFields, planQuery } from "./src/overview.ts";
import { stations, tripArt } from "./art.ts";
import type { CheckinDefaults, CheckinPalette } from "../../../../frame/aiworkspace/controls/tabledefs.ts";
import { creation, setup, wizard, prepPrompts } from "./src/creation.ts";

const HERE = new URL("./", import.meta.url);
const at = (path: string) => new URL(path, HERE);

const SCHEMA = "https://ndn.buckyos.org/schemas/team-trip/v0.json";
const TEMPLATE = {
  id: "team-trip",
  title: "Team trip",
  description: "Explore places, compare routes and budgets with your Agent, then choose an itinerary and share daily travel guides.",
  category: "workspace",
};
const COMPANIONS = "companions";
/** The companions' capabilities on the whole workspace (parent TODO T16), and on a photo directory (directory TODO §3.1). */
const EVERYWHERE = ["read", "append", "update", "delete", "structure", "comment", "export"];
const ON_PHOTOS = { allow: ["read", "append", "comment", "export"], deny: ["update", "delete", "structure"] };

const DATA = {
  schema: SCHEMA,
  wizard,
  bindings: [
    { from: "/members", to: "group", group: COMPANIONS },
    { from: "/members", to: "table", table: "roster", fields: { title: "/name", user_id: "/user_id", did: "/did" } },
    { from: "/lodging", to: "table", table: "places", fields: { title: "/name", address: "/address", lat: "/geo/lat", lon: "/geo/lon", category: { const: "lodging" } } },
    { from: "/notes", to: "table", table: "tips", fields: { who: "/member", kind: "/kind", text: "/text" } },
  ],
};

type Op = Record<string, unknown>;
type Field = Record<string, unknown>;
export const shareTargets = [
  { id: "place", title: "加到地点", selectors: [{ schema: "https://ndn.buckyos.org/schemas/place/v0.json" }], to: "table", target: { entity_id: "places" },
    fields: { title: "/data/value/name", address: "/data/value/address", lat: "/data/value/geo/lat", lon: "/data/value/geo/lon", url: "/url" } },
  { id: "photos", title: "传到照片", selectors: [{ mime: ["image/*", "video/*"] }], to: "directory", target: { entity_id: "photos-d" } },
];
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
  { field_id: "category", name: "Category", type: "select", nullable: true, options: opt(["sight", "food", "lodging", "transport", "shop", "other"]).map((o, i) => ({ ...o, color: ["#0d8464", "#d45e24", "#6654aa", "#3264be", "#b44178", "#566171"][i] })) },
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
  { field_id: "status", name: "旅行状态", type: "select", default: "preparing", options: opt(["preparing", "ready", "travel", "ended"]).map((o, i) => ({ ...o, label: ["筹备中", "筹备完成", "在路上", "结束"][i] })) },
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
const stationColors: Record<string, CheckinPalette> = {
  arashiyama: {
    accent: "#26684F", paper: "#F4F8ED", ink: "#284036",
    stamp_inks: { classic: "#236548", ticket: "#355F78", petal: "#785539" },
  },
  inari: { accent: "#A1331A", paper: "#FFF5E9", stamp_inks: { classic: "#A1331A" } },
  nara: { accent: "#845123", paper: "#FFF9ED", ink: "#433126", stamp_inks: { classic: "#845123" } },
};
export const checkin: CheckinDefaults = {
  media: ref("place_media"),
  timezone_source: { ...ref("trip"), selector: { kind: "table_cell", record_id: "summary", field_id: "timezone" } },
  palette: {
    accent: "#B93B24", paper: "#FFFBF1", ink: "#282622",
    stamp_inks: { classic: "#C33321", ticket: "#235D91", petal: "#207665" },
  },
  by_title: Object.fromEntries(stations.map(({ id, name, arrive, leave }) => [name, {
    tz: TZ, notes: { arrive, leave },
    motif: { ...ref("art-" + id + "-motif"), tint: true }, cover: ref("art-" + id + "-cover"),
    ...(stationColors[id] ? { palette: stationColors[id] } : {}),
  }])),
};
const BASE = { ref: { ...ref("trip"), selector: { kind: "table_cell", record_id: "summary", field_id: "start_date" } }, tz: TZ };
const PERIODS = ["morning", "noon", "afternoon", "evening", "night"];
const PERIOD_COLORS = ["amber", "green", "blue", "purple", "gray"];
const documentField = (field_id: string) => ({ field_id, name: field_id, type: "json", nullable: true });
const ROUTES = [TITLE, documentField("filter"), ...cols("color", "description")];
const CURRENT = [TITLE, select("scope_type", ["all", "group", "member"]), ...cols("scope_id"), relation("item", "Activity", "plan")];
const NOTICES = [TITLE, { field_id: "note", name: "Note", type: "object_ref", target_types: ["buckyos.annotation"] },
  { field_id: "enabled", name: "Enabled", type: "boolean", default: true }, amount("order")];
const PLAN = [
  TITLE, { field_id: "date", name: "Day", type: "date", nullable: true },
  { ...select("period", PERIODS), options: opt(PERIODS).map((o, i) => ({ ...o, label: ["上午", "中午", "下午", "傍晚", "夜间"][i] + " · " + o.label, color: PERIOD_COLORS[i] })) }, ...cols("time"), amount("duration_min"),
  relation("place", "Place", "places"), ...cols("location_text", "group", "route"),
  { ...select("audience", ["all", "members", "pending"]), default: "all" }, people("members"), ...cols("member_names"),
  relation("parent", "Parent", "plan"), ...cols("sort_key"),
  { field_id: "group_ids", name: "工作区组", type: "multi_select", nullable: true, options: opt([COMPANIONS]) },
  { field_id: "activity_tags", name: "活动标签", type: "multi_select", nullable: true, options: opt(["outdoors", "family", "culture", "rest", "reservation"]) },
  documentField("path"), documentField("walk"),
  { field_id: "walk_asset", name: "Walking path", type: "object_ref", target_types: ["buckyos.asset-ref"], nullable: true },
  relation("effective_place", "活动地点", "places"), ...cols("place_category", "chosen"),
  relation("choice", "Alternatives", "choices"), amount("order"),
  { ...select("kind", []), default: "visit", options: opt(["visit", "meal", "lodging", "transport", "meeting", "other", "wake", "sleep"]).map((o, i) => ({ ...o, label: ["游览", "用餐", "住宿", "路线", "集合", "其他", "起床", "睡觉"][i] })) },
  { field_id: "needs_booking", name: "Needs booking", type: "boolean", nullable: true },
  select("charge", ["unknown", "free", "paid"]), { field_id: "method", name: "方式 · 步行/驾车/骑行/公交", type: "text", nullable: true }, ...cols("note", "start_tz", "end_tz", "transfer"),
  relation("origin", "Origin", "places"), relation("destination", "Destination", "places"),
  { field_id: "materials", name: "Materials", type: "object_ref", nullable: true },
  { field_id: "place_address", name: "Place address", type: "text", nullable: true },
  { field_id: "place_cover", name: "Place cover", type: "object_ref", ref_purpose: "image", nullable: true },
];
// the pictures of a place: one row per picture, and the cover of a place is the first `cover` row by priority
const PLACE_MEDIA = [
  TITLE, { field_id: "place", name: "Place", type: "object_ref", ref_purpose: "record", ref_table: "places", required: true },
  { ...select("role", ["cover", "gallery"]), default: "cover" }, amount("priority"),
  { field_id: "image", name: "Image", type: "object_ref", ref_purpose: "image", nullable: true },
];
const COVER_FIELD = { field_id: "cover", name: "Cover", type: "object_ref", ref_purpose: "image", nullable: true };
/** The cover of the place `of` (an expression of the reading table): no layer of views reads another, so each table
 * that shows a cover says this itself. */
const coverOf = (of: string) =>
  `(SELECT m."image#raw" FROM media AS m WHERE m.place = ${of} AND m."role#raw" = 'cover' AND m."image#raw" IS NOT NULL ORDER BY m.priority DESC NULLS LAST, m._id ASC LIMIT 1)`;
const location = `CASE WHEN self."kind#raw" = 'transport' THEN self.origin ELSE coalesce(self.origin, self.place) END`;
const VIEWS: Record<string, Op> = {
  plan: { tables: { places: ref("places"), media: ref("place_media"), alternatives: ref("choices") },
    columns: {
      effective_place: `CASE WHEN self."kind#raw" = 'transport' THEN self."origin#raw" ELSE coalesce(self."origin#raw", self."place#raw") END`,
      place_address: `(SELECT l.address FROM places AS l WHERE l._id = ${location})`,
      place_category: `(SELECT l."category#raw" FROM places AS l WHERE l._id = ${location})`,
      place_cover: coverOf(location),
      chosen: "CASE WHEN (SELECT a.selected FROM alternatives AS a WHERE a._id = self.choice) = self._id THEN 'yes' ELSE 'no' END",
    } },
  places: { tables: { media: ref("place_media") }, columns: { cover: coverOf("self._id") } },
};
VIEWS.draft_plan = { ...VIEWS.plan, tables: { ...VIEWS.plan.tables as Op, alternatives: ref("draft_choices") } };
const look = { accent: { field_id: "period" }, heading: { field_id: "period", cases: { evening: "serif", night: "serif" }, default: "sans" }, radius: 14 };
const stopCard = { mode: "timeline", title: "title", time: "time", period: "period", summary: "note", place: "effective_place", location: "location_text",
  status: "kind", action: "open", thumbnail: "place_cover", appearance: look };
const eq = (field_id: string, value: unknown) => ({ op: "cmp", field_id, operator: "eq", value });
/** What each table says about itself (Table 内核与扩展 TODO E1–E4): its forms, the ways it is shown, its card. */
const timeFields = { group: "时长与预约", fields: ["duration_min", "period", "time", "start_tz", "end_tz"] };
const person_source = { field: "members", source: { entity_id: "roster" }, did: "did", name: "title" };
const attendees = { group: "参与范围", fields: ["audience", "group_ids", "members", "member_names"] };
export function bookingConfig(accounting: boolean) {
  const fields = ["title", "kind", "date", "end_date", "service_time", "status", "assignee", "tips", "cover", "parent", "members", "member_names"];
  if (accounting) fields.push("billing", "currency", "quote", "paid");
  return {
    form: "order",
    forms: [{ id: "order", title: "订单 · Order", person_source, fields }],
    displays: [
      { id: "summary", title: "订单卡片 · Cards", config: { layout: "cards" } },
      { id: "grid", title: "订单明细 · Grid", config: { layout: "grid" } },
    ],
    card: {
      mode: "summary", style: "media", action: "open", title: "title", kind: "kind", date: "date", end_date: "end_date",
      time: "service_time", summary: "tips", thumbnail: "cover", status: "status", assignee: "assignee",
      ...(accounting ? { paid: "paid", quote: "quote", currency: "currency" } : {}), appearance: { accent: { field_id: "status" } },
    },
    order_source: { source: ref("order-sources"), title: "title", ...(accounting ? { paid: "paid", currency: "currency" } : {}) },
    attachments: { shared: ref("booking-files"), private: ref("private-files") },
    related_todos: { source: ref("todos"), field: "booking", defaults: { category: "booking" } },
    tree_notice: "层级变更不会自动改账，记账时请核对计费归属。删除将保留待办与凭证，请复核关联行程和费用。",
  };
}
const CONFIGS: Record<string, Op> = {
  plan: {
    form: "stop",
    forms: [
      { id: "stop", person_source, title: "活动 · Stop", prefill_title_from: "place",
        fields: ["title", "date", "kind", "activity_tags", attendees, { group: "地点与移动", fields: ["place", "location_text", "origin", "destination", "method", "path"] },
          timeFields, "choice", "needs_booking", "note", "place_address", "place_cover"] },
      { id: "segment", person_source, title: "路线 · Transfer", fields: ["title", "date", "kind", "origin", "destination", "method", "path", "location_text", attendees,
        timeFields, "activity_tags", "choice", "needs_booking", "note"] },
    ],
    displays: [
      { id: "by-day", title: "按天 · By day", sorts: byDate, fixed: ["sorts"],
        config: { tree_date_field: "date", layout: "cards", card: { ...stopCard, date: "date", style: "media" } } },
      { id: "segments", title: "路线活动 · Transfers", form: "segment", filter: eq("kind", "transport"), sorts: byDate,
        config: { tree_date_field: "date", layout: "grid" }, create_defaults: { kind: "transport", method: "walking", audience: "all" } },
      { id: "meals", title: "餐饮 · Meals", filter: eq("kind", "meal"), sorts: [{ field_id: "date", direction: "asc" }],
        config: { tree_date_field: "date", layout: "cards", card: { ...stopCard, date: "date", mode: "summary", style: "compact" } }, create_defaults: { kind: "meal" } },
      { id: "needs-booking", title: "需预订 · Needs booking", filter: eq("needs_booking", true), sorts: [{ field_id: "date", direction: "asc" }],
        config: { layout: "grid" }, create_defaults: { needs_booking: true } },
    ],
  },
  places: {
    checkin,
    form: "place-edit",
    forms: [{ id: "place-edit", title: "地点 · Place", schema_id: "buckyos.place@1",
      stamp: { field: "default_stamp", directory: ref("stamps-d"), prompt: "请用 gen_image 生成圆形旅行纪念章候选图。地点 {{title}}，类型 {{category}}，特征 {{features}}。构图简洁、清晰，方形透明背景。" },
      fields: ["title", "category", "candidate", "address", { editor: "map-point", title: "入口 · Entrance", fields: { lat: "lat", lon: "lon" } },
        { editor: "map-point", title: "出口 · Exit", fields: { lat: "end_lat", lon: "end_lon" } }, "note", "reason", "url", "tags"] }],
    displays: [{ id: "restaurants", title: "餐厅 · Restaurants", schema_id: "buckyos.place@1", filter: eq("category", "food"), sorts: [{ field_id: "title", direction: "asc" }],
      config: { layout: "cards", card: { mode: "summary", style: "media", title: "title", summary: "address", status: "category", appearance: { accent: { field_id: "category" } }, thumbnail: "cover" } },
      form: "place-edit", create_defaults: { category: "food" } }],
    card: { mode: "summary", style: "cover", title: "title", summary: "address", status: "category", appearance: { accent: { field_id: "category" } }, thumbnail: "cover", action: "open" },
  },
  bookings: bookingConfig(true),
};
CONFIGS.draft_plan = { ...CONFIGS.plan, displays: [] };
const BOOKINGS = [
  TITLE, { ...select("kind", []), name: "类型", options: opt(["lodging", "transport", "ticket", "restaurant", "other"]).map((o, i) => ({
    ...o, label: ["住宿", "交通", "门票", "餐饮", "其他"][i], icon: ["bed", "plane", "ticket", "utensils", "star"][i],
  })) },
  { field_id: "date", name: "服务日", type: "date", nullable: true },
  { field_id: "end_date", name: "结束日", type: "date", nullable: true },
  { ...cols("service_time")[0], name: "服务时间" },
  { ...select("status", []), name: "办理进度", default: "to-book", options: opt(["to-book", "partial", "booked", "cancelled", "review"]).map((o, i) => ({
    ...o, label: ["待预订", "部分完成", "已预订", "已取消", "待复核"][i],
    color: ["blue", "amber", "green", "gray", "red"][i], icon: ["clock", "half", "check", "dash", "flag"][i],
  })) },
  { ...people("assignee"), name: "负责人" }, { ...people("members"), name: "覆盖成员" },
  { ...cols("member_names")[0], name: "其他成员姓名" },
  { ...cols("tips")[0], name: "旅行提示" }, { ...COVER_FIELD, name: "封面" },
  relation("parent", "父订单", "bookings"), ...cols("order"),
  { ...select("billing", []), name: "计费归属", default: "independent", options: opt(["independent", "summary", "included"]).map((o, i) => ({
    ...o, label: ["独立计费", "组合汇总（只计独立子单）", "已含在其他订单中（仅展示分摊）"][i],
  })) },
  { ...cols("currency")[0], name: "币种" }, { ...amount("quote"), name: "报价" }, { ...amount("paid"), name: "实付" },
];
const ORDER_SOURCES = [
  TITLE, ...cols("identity", "object_id", "object").map(field => ({ ...field, required: true, nullable: false })),
  ...cols("previous"), { ...relation("target", "Order", "bookings"), required: true, nullable: false },
];
const LINKS = [TITLE, relation("item", "Plan", "plan"), relation("booking", "Order", "bookings"), ...cols("confirmed_version"), amount("nights")];
const EXPENSES = [TITLE, ...cols("currency"), amount("budget"), amount("paid"), relation("booking", "Order", "bookings")];
const PREP = "page-prep", OVERVIEW = "page-itinerary", ORDERS = "page-bookings", NOTES = "page-tips", PHOTOS = "page-photos";
const PAGES = [
  { id: PREP, title: "筹备 · Prepare" }, { id: OVERVIEW, title: "行程 Overview" },
  { id: ORDERS, title: "预订 · Bookings" }, { id: NOTES, title: "Notes" }, { id: PHOTOS, title: "照片 · Photos" },
];
const item_fields = { place: "place", date: "date", time: "time", duration: "duration_min", timezone: "start_tz", title: "title" };
export const visit_fields = { ...item_fields, end_timezone: "end_tz", kind: "kind", segment_kind: "transport", origin: "origin", destination: "destination", stamp: "default_stamp", place_title: "title", checkin: true };
export const visitBindings = { places: ref("places"), stops: ref("plan"), roster: ref("roster"), photos: ref("photos-d"), stamps: ref("stamps-d") };
const prepSources = ["outlines", "drafts", "draft_plan", "draft_choices", "prep_jobs", "budgets", "quotes", "plan_history"];
const inputs = { ...Object.fromEntries(prepSources.map(k => [k, k])), materials: "materials-d", media: "place_media", routes: "trip_routes", current: "current_activities", notices: "notices", trip: "trip", roster: "roster", places: "places", choices: "choices", stops: "plan", todos: "todos",
  events: "itinerary-events", bookings: "bookings", coverage: "booking-links", expenses: "expenses", photos: "photos-d", stamps: "stamps-d", footprints: "footprints" };
const bindings = Object.fromEntries(Object.entries(inputs).map(([k, id]) => [k, ref(id)]));
const open = (page: string, target = page, extra: Op = {}) => ({ kind: "open", surface: ref(page), destination: ref(target), ...extra });
const focus = { record: "{{event.record}}", binding: "stops", reveal: true };
const on = {
  place: open(PREP, "research-map", { record: "{{event.record}}", binding: "places" }),
  research: open(PREP, "research"),
  materials: open(PREP, "materials-panel"),
  tasks: open(PREP, "todos-1"),
  official: open(PREP, "plan-1"),
  preview: open(OVERVIEW, "overview-table", { reveal: true, params: { route: "{{event.route}}", day: "all", member: "", group: "", kind: "", tag: "", activity: "" } }),
  edit: open(PREP, "plan-1", { record: "{{event.record}}", binding: "stops" }),
  map: open(OVERVIEW, "places-map", focus), table: open(OVERVIEW, "overview-table", focus),
  locate: open(OVERVIEW, "overview-table", { reveal: true, params: { day: "{{event.day}}" } }),
  order: [
    open(ORDERS, "bookings-1", { record: "{{event.record}}", binding: "bookings" }),
    open(ORDERS, "bookings-1", { reveal: true }),
  ],
};
const actions = {
  discussion: { instance: ref("organizer"), source: ref("plan") },
  calendar: { instance: ref("organizer"), source: ref("plan") },
  record: [{ instance: ref("finish-trip"), source: ref("todos"), record_id: "memory" },
    { instance: ref("organizer"), source: ref("plan"), title: "设为当前活动" }],
};
const toolbar = { zones: { quick: {
  selection: { ...visit_fields, source: ref("plan"), map: ref("places-map"), field: "date", param: "day", all: "all", empty: "none", label: "关联行程（可选）",
    place: ref("places"), place_field: visit_fields.place, mirror: { prefix: "trip-day-", strip: "D", after: "plan" } },
  items: [
    { action: "upload", title: "上传照片或视频", target: ref("photos-d") },
    { action: "footprint", target: ref("footprints"), bindings: visitBindings },
    { action: "note", target: ref(NOTES) },
  ],
} } };
const modes = { research: "research", "materials-panel": "materials", planning: "planning", organizer: "prepare", "finish-trip": "finish", "prep-orders": "orders", coverage: "orders", "trip-bar": "bar" };
const mobile_album = { hero: "hero", title_field: "title", end_field: "end_date" };
export const photoDefaults = {
  [PHOTOS]: { extend_to_edges: [ref("photos"), ref("all-photos")] },
  photos: { mobile_album },
  "all-photos": { mobile_album: { ...mobile_album, wall: ref("photos") } },
};
const migration = {
  cells: Object.fromEntries(Object.entries(modes).map(([key, mode]) => [key, mode === "bar" ? { trip_bar: true } : { trip_panel: mode }])),
  surfaces: PAGES.map(p => p.id).filter(id => id !== NOTES && id !== ORDERS && id !== PREP),
  defaults: {
    [PREP]: ["context_actions", "interactive"], [NOTES]: ["context_actions", "interactive", "theme"], [ORDERS]: ["context_actions", "interactive"],
    "overview-table": ["stop_fields", "item_fields", "filter_presets"], "places-map": ["stop_fields", "item_fields", "phone_overview", "phone_presenter", "phone_prepare_walks", "place_detail"],
    "plan-1": ["stop_fields"], "itinerary-1": ["plan_fields"],
    [PHOTOS]: ["extend_to_edges"],
    photos: ["item_fields", "mobile_album"], "all-photos": ["item_fields", "mobile_album"],
  },
  replace: { [OVERVIEW]: ["params", "toolbar"], "places-map": ["day", "stop_fields", "item_fields"], "overview-table": ["stop_fields", "item_fields"] },
  copy_keys: { "overview-table": ["bindings", "on"] }, remove: ["trip", "trip_day"],
  pages: [
    { prefix: "trip-day-", marker: "trip_day", cell: "-nav", match: { trip_panel: "day" }, from: "organizer", inherit: { [PREP]: ["context_actions"], [OVERVIEW]: ["toolbar"] },
      within: { "-plan": { from: "overview-table", config: ["stop_fields", "item_fields"] }, "-photos": { from: "all-photos", config: ["item_fields"] } },
      config: { mode: "day", day: "$value" } },
    { id: "page-memory", marker: "trip_day", cell: "-nav", match: { trip_panel: "publish" }, from: "organizer", inherit: { [PREP]: ["context_actions"] },
      within: { "-highlights": { from: "all-photos", config: ["item_fields"] } }, config: { mode: "publish", day: null } },
  ],
};
let definition: string;
const content = (page: string) => `${page}-content`;
const table = (id: string, page: string, order: string, name: string, fields: Field[], schema?: string): Op => ({
  op: "entity.create", entity_id: id, type_id: "buckyos.table-source", parent_id: content(page), order_key: order, name,
  ...(schema ? { schema_id: schema } : {}), payload: { title_field_id: fields[0].field_id, fields,
    ...(["plan", "draft_plan", "todos", "itinerary-events"].includes(id) ? { base_date: BASE } : {}),
    ...(["plan", "draft_plan"].includes(id) ? { tree: { parent_field: "parent", order_field: "sort_key" } } : {}),
    ...(["todos", "bookings"].includes(id) ? { tree: { parent_field: "parent", order_field: "order" } } : {}),
    ...(CONFIGS[id] ? { config: CONFIGS[id] } : {}),
  },
});
const box = (x: number, y: number, w: number, h: number, fill = "alternate") => ({
  x, y, w, h, viewport: { anchor: "top-left", device: "phone", w, h, fill },
});
const alternate = (x: number, y: number, w: number, h: number) => ({
  x, y, w, h, viewport: { anchor: "top-left", w, h, fill: "alternate" },
});
export const bookingSecondary = ["coverage", "coverage-1", "expenses-1"].map(ref);
export const notesWall = {
  op: "entity.create", entity_id: "notes-wall", type_id: "buckyos.container", parent_id: NOTES, order_key: "a",
  placement: box(0, 0, 1000, 740, "primary"),
  payload: { kind: "sticky-note-wall", layout: { mode: "free" }, title: "便签墙 · Notes" },
};
export const notesDefaults = { default_note_wall: ref(notesWall.entity_id), extend_to_edges: ref(notesWall.entity_id) };
const cell = (id: string, page: string, order: string, source: string, title: string, placement?: Op, extra: Op = {}, type = "table"): Op => ({
  op: "entity.create", entity_id: id, type_id: "buckyos.cell", parent_id: page, order_key: order, placement,
  payload: { view: { type }, source_ref: ref(source), title, ...extra },
});
const control = (id: string, page: string, order: string, kind: string, title: string, placement: Op | undefined, bindings: Op, config: Op = {}): Op => ({
  op: "entity.create", entity_id: id, type_id: "buckyos.container", parent_id: page, order_key: order, placement,
  payload: { kind, layout: { mode: "data" }, title, bindings, config },
});
const panel = (id: keyof typeof modes, page: string, order: string, title: string, placement: Op): Op[] => [
  { op: "entity.create", entity_id: id, type_id: "buckyos.cell", parent_id: page, order_key: order, placement,
    payload: { view: { type: "html" }, def_ref: ref(definition), title, bindings, on,
      config: { mode: modes[id], ...(["organizer", "research"].includes(id) ? { start_on_adoption: true } : {}), ...(["prepare", "materials", "research"].includes(modes[id]) ? { agent_tasks: true } : {}), ...(modes[id] === "orders" ? { accounting: "{{data:/accounting}}" } : {}),
        task: "memory", overview: ref(OVERVIEW), table: ref("overview-table"), map: ref("places-map"), actions, toolbar, item_fields, visit_fields, active, stop_fields: stopFields } } },
];
export const tasks = [
  ["tickets", "买票"], ["assign", "确定经办人", "tickets"], ["check", "核对成员", "tickets"], ["compare", "比价", "tickets"],
  ["pay", "付款前确认", "tickets"], ["proof", "私下保存凭证，仅记录核对进度", "tickets"],
  ["hotel", "订房"], ["stay", "核对日期", "hotel"], ["count", "核对人数", "hotel"], ["rooms", "选房间", "hotel"],
  ["result", "确认订房结果", "hotel"], ["departure", "手动设置出发日 D0"], ["review", "复核预订与行程"],
  ["collect", "整理照片和视频"], ["memory", "完成旅行回忆页"],
].map(([record_id, title, parent], i) => ({ record_id, values: {
  title, status: "todo", order: String.fromCharCode(98 + i),
  ...(["tickets", "hotel", "review"].includes(parent || record_id) ? { category: "booking" } : {}),
  ...(record_id === "review" ? { due: "D-3" } : {}),
  ...(parent ? { parent: { ...ref("todos"), version: { mode: "live_head" }, selector: { kind: "table_record", record_id: parent } } } : {}),
} }));
const activityBindings = { footprints: ref("footprints"), ...visitBindings, choices: ref("choices") };
const media = { footprints: ref("footprints"), items: ref("plan"), places: ref("places") };
const album = { item_fields, layout: "photos", accept: "media", group: "day", sort: "captured", tz: TZ,
  base_date: { ...ref("trip"), record_id: "summary", field_id: "start_date" } };
export const phoneMap = { phone_overview: true, phone_presenter: ref("trip-bar"), phone_prepare_walks: "准备步行路径" };
export const placeInfo = { cover: "cover", overview: { description: "note", attachments: ["resources"] } };
export const placeDetail = {
  ...placeInfo,
  presenter: ref("trip-bar"), actions: ["set", "clear"],
  album: { page: ref(PHOTOS), cell: ref("all-photos") },
};
export const phoneBar = { anchor: "bottom-left", dx: 10, dy: 4, w: 132, h: 44 };

function itinerary() {
  return { layout: { extend_to_top: ref("overview-table"), extend_to_bottom: ref("overview-table"), extend_to_edges: ref("places-map") }, blocks: [
    cell("overview-table", OVERVIEW, "c", "plan", "行程", box(842, 0, 482, 650, "primary"), {
      def_ref: ref(definition), bindings, on,
      config: { mode: "plan", actions, toolbar, visit_fields, active, ...tableConfig, item_fields: { ...visit_fields, mine: true } },
    }, "html"),
    control("places-map", OVERVIEW, "b", "map", "行程地图", box(0, 0, 828, 650), {
      places: [ref("places")], photos: ref("photos-d"), stops: planQuery, palette: ref("trip_routes"), choices: ref("choices"), footprints: ref("footprints"),
    }, { ...mapConfig, item_fields, list: ref("overview-table"), place_detail: placeDetail, ...phoneMap }),
  ] };
}

export function upgradeDefinitions() {
  return operations({}, [], { layout: {}, blocks: [
    cell("overview-table", OVERVIEW, "c", "plan", "Plan", box(842, 0, 482, 650), {
      bindings: activityBindings, sorts: byDate,
      filter, config: { ...tableConfig, layout: "cards", item_fields: { ...visit_fields, mine: true }, card: { ...stopCard, date: "date", style: "media" } },
      fields: Object.entries({ title: 130, date: 108, time: 72, period: 116, place: 128, effective_place: 128, origin: 128, destination: 128, group_ids: 84, kind: 84, duration_min: 80, place_cover: 94, location_text: 142, note: 160 }).map(([field_id, width]) => ({ field_id, width })),
    }),
    control("places-map", OVERVIEW, "b", "map", "行程地图", box(0, 0, 828, 650, "primary"), {
      places: [ref("places")], stops: { ...ref("plan"), selector: { kind: "table_view", cell_id: "overview-table" } },
      palette: ref("trip_routes"), choices: ref("choices"), footprints: ref("footprints"),
    }, { ...mapConfig, item_fields }),
  ] });
}
export function setDefinition(id: string) { definition = id; }

const flagField = (field_id: string, value = false) => ({ field_id, name: field_id, type: "boolean", default: value });
export const prepLayout = {
  html_slots: 12,
  params: { embedded: true, definitions: [{ id: "selection", title: "关注的大纲", type: "text", all_value: "", expose: true }, { id: "preview_point", title: "预览位置", type: "text", all_value: "", expose: true }] },
  visible_when_populated: [
    { sources: ["places", "outlines", "drafts", "plan"].map(ref),
      blocks: ["research", "research-map", "places-1", "todos-1", "materials-panel", "materials-1", "roster-1", "place-media-1"].map(ref) },
    { sources: [ref("plan")], blocks: ["planning", "choices-1", "plan-1", "prepare-map", "itinerary-1", "prep-orders", "finish-trip"].map(ref) },
  ],
};
export const preparationIds = [...prepSources, "materials-d", "research", "research-map", "materials-panel", "materials-1"];
function preparationTables() {
  const fields = PLAN.map((f: Field) => f.ref_table === "plan" ? { ...f, ref_table: "draft_plan" } :
    f.ref_table === "choices" ? { ...f, ref_table: "draft_choices" } : f);
  return [
    table("outlines", PREP, "na", "路线大纲 · Outlines", [TITLE, ...cols("request", "notes", "lodging"), documentField("places")]),
    table("drafts", PREP, "nb", "行程草案 · Drafts", [TITLE, ...cols("outline", "request", "notes", "budget_note"), documentField("snapshot"), documentField("style"), flagField("archived")]),
    table("draft_choices", PREP, "nc", "草案备选组", [TITLE, ...cols("draft", "original")]),
    table("draft_plan", PREP, "nd", "草案活动 · Draft plan", [...fields, ...cols("draft", "original")]),
    { op: "table.add_field", source_id: "draft_choices", field: relation("selected", "Selected activity", "draft_plan") },
    table("prep_jobs", PREP, "ne", "筹备任务 · Requests", [TITLE, ...cols("kind", "target", "snapshot", "state", "detail", "created_at", "author")]),
    table("budgets", PREP, "nf", "预算版本 · Estimates", [TITLE, ...cols("draft", "request", "version", "notes", "assumptions", "currency"), amount("people"), amount("limit"), flagField("complete")]),
    table("quotes", PREP, "ng", "参考费用 · Quotes", [TITLE, ...cols("budget", "date", "service_time", "member_names", "quantity", "currency", "basis", "parent"),
      ...BOOKINGS.filter(f => ["kind", "billing"].includes(f.field_id)), documentField("items"), amount("nights"), amount("quote"),
      flagField("needs_booking"), { ...select("status", ["to-book"]), default: "to-book" }]),
    table("plan_history", PREP, "nh", "历史行程 · History", [TITLE, ...cols("snapshot", "batch"), amount("part")]),
    { op: "entity.create", entity_id: "materials-d", type_id: "buckyos.dir", parent_id: content(PREP), order_key: "ni", name: "素材库 · Materials", payload: { members: {} } },
  ];
}

function operations(theme: Op, assets: Op[], overview: { layout: Op; blocks: Op[] } = itinerary()): Op[] {
  const pages: Op[] = PAGES.flatMap((p, i) => [
    { op: "entity.create", entity_id: content(p.id), type_id: "buckyos.container", parent_id: "canvas-content", order_key: String.fromCharCode(98 + i),
      payload: { kind: "folder", title: p.title, system: "surface_content", surface_id: p.id } },
    { op: "entity.create", entity_id: p.id, type_id: "buckyos.container", parent_id: "surfaces", order_key: String.fromCharCode(98 + i),
      payload: { kind: "surface", layout: { mode: [NOTES, ORDERS].includes(p.id) ? "flow" : "free" }, title: p.title, content_folder_id: content(p.id),
        config: { context_actions: actions, interactive: true,
          ...(p.id === PREP ? prepLayout : {}),
          ...(p.id === ORDERS ? { secondary: bookingSecondary } : {}),
          ...(p.id === NOTES ? { theme: { creators: true }, ...notesDefaults } : {}),
          ...(p.id === PHOTOS ? photoDefaults[PHOTOS] : {}),
          ...(p.id === OVERVIEW ? { params, toolbar, ...overview.layout } : {}) } } },
  ]);
  return [
    { op: "entity.create", entity_id: "trip-art", type_id: "buckyos.container", parent_id: "data", order_key: "t",
      name: "Travel illustrations", payload: { kind: "folder", title: "Travel illustrations" } },
    ...assets,
    ...pages,
    { op: "entity.set_props", entity_id: "root", key: "config", props: { record_selection: { members: ref("plan"), groups: ref("choices"), group_field: "choice", selected_field: "selected" }, default_surface: PREP, tags: ["旅游"], share_targets: shareTargets,
      theme: { ...theme, note_look: "sand", note_looks: { "buckyos.place@1": "placeGuide" }, styles: {
        placeGuide: { for: "note", title: "地点攻略", background: "#faf3df", color: "#34342d", inset: [16, 16, 16, 16], background_image: { asset: "art-guide", slice: [16, 16, 16, 16] } },
        sand: { for: "note", title: "旅途 · Travel", background: "#fff6d8", color: "#3a3000" } } } } },
    table("trip", PREP, "b", "Trip summary", [...TRIP, ...cols("timezone", "month", "days", "team_size", "team_type", "accounting", "currency", "note", "origin"), documentField("adoption"), documentField("style"), documentField("handbook")]),
    { op: "table.insert_records", source_id: "trip", records: [{ record_id: "summary", values: {
      title: "Trip to {{data:/destination/name}}", destination: "{{data:/destination/name}}", start_date: "{{data:/dates/start_date}}", end_date: "{{data:/dates/end_date}}", timezone: TZ,
      month: "{{data:/month}}", days: "{{data:/days}}", team_size: "{{data:/team_size}}", team_type: "{{data:/team_type}}",
      accounting: "{{data:/accounting}}", currency: "{{data:/currency}}", note: "{{data:/note}}" } }] },
    table("roster", PREP, "c", "Travellers", [TITLE, ...cols("user_id", "did")]),
    table("places", PREP, "d", "Places", [...PLACE, ...cols("tags", "default_stamp", "reason", "request"), documentField("resources"), amount("end_lat"), amount("end_lon"),
      { field_id: "candidate", name: "候选", type: "boolean", default: false }, COVER_FIELD], "buckyos.place@1"),
    table("choices", PREP, "e", "Alternatives", [TITLE, ...cols("from_draft")]),
    table("plan", PREP, "f", "Plan", [...PLAN, ...cols("from_draft")]),
    ...preparationTables(),
    { op: "table.add_field", source_id: "choices", field: relation("selected", "Selected plan", "plan") },
    table("trip_routes", PREP, "fa", "旅游路线", ROUTES),
    { op: "table.insert_records", source_id: "trip_routes", records: [{ record_id: "all", values: { title: "全部行程", color: "#214878", description: "按天查看所有安排", filter: {} } }] },
    table("current_activities", PREP, "fb", "当前活动", CURRENT),
    table("notices", PREP, "fc", "重要通知", NOTICES),
    table("place_media", PREP, "fm", "Place media", PLACE_MEDIA),
    ...Object.entries(VIEWS).map(([entity_id, value]) => ({ op: "entity.set_keys", entity_id, keys: [{ key: "view", value, expect: { rev: 0 } }] })),
    table("itinerary-events", PREP, "g", "Independent events", CALENDAR, "buckyos.calendar@1"),
    { op: "entity.create", entity_id: "booking-notes", type_id: "buckyos.richtext", parent_id: content(ORDERS), order_key: "a", name: "预订备注（团队共享）",
      payload: { content: { type: "doc", content: [{ type: "paragraph", attrs: { block_id: "booking-notes-body" } }] } } },
    table("bookings", ORDERS, "b", "Bookings", [...BOOKINGS, ...cols("from_quote")]),
    table("order-sources", ORDERS, "e", "Authorized orders", ORDER_SOURCES, "buckyos.order@1"),
    ...["booking-files", "private-files"].map((id, i) => ({ op: "entity.create", entity_id: id, type_id: "buckyos.dir", parent_id: content(ORDERS),
      order_key: i ? "g" : "f", name: i ? "私人凭证" : "共享预订材料", payload: { members: {}, ...(i ? { meta: { private: true } } : {}) } })),
    table("todos", PREP, "h", "Travel tasks", [...TODO, relation("parent", "Parent", "todos"), people("assignee"),
      relation("booking", "关联订单", "bookings"), ...cols("category", "request"), relation("item", "活动", "plan")], "buckyos.todo@1"),
    { op: "table.insert_records", source_id: "todos", records: tasks },
    table("booking-links", ORDERS, "c", "Booking coverage", LINKS),
    table("expenses", ORDERS, "d", "Expenses", EXPENSES),
    table("tips", NOTES, "b", "Team tips", TIPS),
    table("footprints", PHOTOS, "b", "Footprints", FOOTPRINTS, "buckyos.footprint@1"),
    ...["photos", "stamps"].map((id, i) => ({ op: "entity.create", entity_id: id + "-d", type_id: "buckyos.dir", parent_id: content(PHOTOS),
      order_key: i ? "y" : "z", name: i ? "Trip stamps" : "Photos", payload: { members: {}, ...(i ? { meta: { footprint_stamps: true } } : {}) } })),
    ...panel("organizer", PREP, "a", "旅行意图 · Trip brief", box(0, 0, 760, 510, "primary")),
    ...panel("research", PREP, "ab", "选地点 · Explore", box(0, 544, 630, 572)),
    control("research-map", PREP, "ac", "map", "候选地点 · Places", box(656, 544, 730, 572), { places: [ref("places")] },
      { place_detail: placeInfo, selection_list: { source: ref("outlines"), field: "places", param: "selection", preview: "preview_point", description: "note",
        title: "加入路线 · Add to", empty: "仅作候选 · Candidate only" } }),
    cell("places-1", PREP, "ad", "places", "编辑地点 · Places", box(1412, 544, 664, 572), {
      config: { focus_target: ref("research-map"), zoom_preview: "table" } }),
    control("todos-1", PREP, "g", "todo", "行前与收尾", box(786, 0, 600, 510), { items: ref("todos") }),
    ...panel("materials-panel", PREP, "h", "素材与手册 · Materials & guides", box(1412, 0, 664, 510)),
    cell("materials-1", PREP, "i", "materials-d", "素材库 · Materials", box(2102, 0, 550, 510), { config: {} }, "directory"),
    cell("place-media-1", PREP, "ia", "place_media", "地点配图 · Place images", box(2102, 544, 550, 260)),
    cell("roster-1", PREP, "ib", "roster", "同行者 · Travellers", box(2102, 836, 550, 280)),
    cell("plan-1", PREP, "j", "plan", "正式行程 · Plan", box(0, -624, 1040, 584), { sorts: byDate, config: { tree_date_field: "date", stop_fields: stopFields, item_fields: visit_fields, zoom_preview: "table" }, bindings: activityBindings }),
    control("prepare-map", PREP, "ja", "map", "准备步行路径", box(1066, -624, 660, 584), {
      places: [ref("places")], stops: { entity_id: "plan", selector: { kind: "table_view", cell_id: "plan-1" } },
      choices: ref("choices"), palette: ref("trip_routes"),
    }, { stop_fields: { ...stopFields, prepare_walks: "准备步行路径" } }),
    ...panel("planning", PREP, "jb", "旅游路线 · 团队 · 检查行程 · 通知", box(0, -1250, 620, 586)),
    control("itinerary-1", PREP, "jc", "calendar", "日历", box(646, -1250, 1080, 586), {
      events: [ref("itinerary-events")], todo: [ref("todos")], plans: [ref("plan")], choices: [ref("choices")], footprints: ref("footprints"),
    }, { plan_fields: { title: "title", date: "date", time: "time", period: "period", duration_min: "duration_min", timezone: "start_tz", choice: "choice", selected: "selected" } }),
    cell("choices-1", PREP, "jd", "choices", "活动备选 · Alternatives", box(1752, -624, 616, 324)),
    ...panel("finish-trip", PREP, "je", "完成旅行回忆页", box(1752, -268, 616, 228)),
    ...panel("prep-orders", PREP, "jf", "预订核对", box(1752, -1250, 616, 586)),
    ...overview.blocks,
    ...panel("trip-bar", OVERVIEW, "a", "行程查看条", { viewport: { anchor: "top-left", w: 750, h: 68, role: "toolbar",
      phone: phoneBar } }),
    cell("booking-notes-1", ORDERS, "a", "booking-notes", "预订备注（团队共享）", undefined,
      { config: { placeholder: "预订备注（团队共享） · 写下办理安排和提醒，请勿填写个人票据信息" } }, "richtext"),
    cell("bookings-1", ORDERS, "b", "bookings", "订单 · Bookings", undefined,
      { config: { layout: "cards", expand_depth: 1, add_label: "添加订单" } }),
    control("bookings-todos", ORDERS, "c", "todo", "预订待办 · Tasks", undefined, {
      items: { ...ref("todos"), selector: { kind: "table_query", tree: false, filter: { op: "or", args: [
        { op: "cmp", field_id: "booking", operator: "is_not_empty" }, eq("category", "booking"),
      ] } } },
    }, { create_defaults: { category: "booking" }, fit_content: true }),
    ...panel("coverage", ORDERS, "d", "预订核对", alternate(0, 0, 510, 760)),
    cell("coverage-1", ORDERS, "e", "booking-links", "行程与订单", alternate(530, 390, 850, 370)),
    cell("expenses-1", ORDERS, "f", "expenses", "预算与实际", alternate(530, 780, 850, 460)),
    notesWall,
    cell("tips-1", NOTES, "b", "tips", "团队偏好 · Tips", undefined, {
      config: { layout: "cards", card: { mode: "summary", title: "who", status: "kind", summary: "text" } },
    }),
    cell("photos", PHOTOS, "b", "photos-d", "精选照片", box(0, 0, 870, 620, "primary"), {
      bindings: media, config: { ...album, ...photoDefaults.photos, wall: true, mode: "wall", wall_group: "place", wall_groups: { mexico: "day", kyoto: "place" }, target: 3, preset: "everyone",
        presets: [{ id: "everyone", name: "Everyone" }, { id: "mine", name: "My uploads", filter: { op: "cmp", field_id: "added_by", operator: "eq", value: { $viewer: true } } }] },
    }, "directory"),
    cell("all-photos", PHOTOS, "c", "photos-d", "全部照片和视频", box(0, 640, 870, 460), { bindings: media, config: { ...album, ...photoDefaults["all-photos"] } }, "directory"),
    cell("stamps", PHOTOS, "d", "stamps-d", "章库", box(890, 840, 500, 260), { config: { accept: "media", layout: "photos" } }, "directory"),
    ...["passport", "timeline"].map((style, i) => cell("footprints-" + style, PHOTOS, i ? "f" : "e", "footprints", i ? "时间线" : "旅行护照", box(890, i * 420, 500, 400), {
      bindings: visitBindings, config: { layout: "cards", item_style: "footprint." + style, visit_fields }, sorts: [{ field_id: "occurred_at", direction: "asc" }],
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
  const component = {
    manifest_version: 7, ident: { author_did: "did:bns:buckyos", name: "journey" }, kind: "html", host_api: 8,
    title: "Team trip", accepts: ["buckyos.table-source"], allow_no_source: true, default_size: { w: 560, h: 320 },
    bindings: Object.fromEntries(Object.keys(inputs).map(name => [name, { accepts: [["photos", "stamps", "materials"].includes(name) ? "buckyos.dir" : "buckyos.table-source"] }])),
    events: Object.fromEntries([...Object.keys(on), "orders", "overview", "notes", "album"].map(name => [name, { title: name, ...(["map", "table", "order", "locate", "preview", "edit", "place"].includes(name)
      ? { params: { [name === "locate" ? "day" : name === "preview" ? "route" : "record"]: { type: "string" } } } : {}) }])),
    entry: { html: "view.html", js: "behavior.js", css: "style.css" },
  };
  const src = (name: string) => Deno.readTextFileSync(at("src/" + name));
  const source = {
    "component.json": JSON.stringify(component, null, 2),
    "view.html": '<main id="app"></main>',
    "style.css": ["panel.css", "bar.css", "plan.css", "plan-route.css", "preparation.css", "adoption.css", "materials.css"].map(src).join("\n"),
    "behavior.js": [src("labels.js"), src("planning.js"), src("bookings.js"), src("pages.js"), src("organize.js"), src("panel.js"),
      "const prepPrompts = " + JSON.stringify(prepPrompts) + ";", src("prep-agent.js"), src("materials.js"), src("adoption.js"), src("preparation.js"),
      src("landscapes.js"), src("icons.js"), isSubactivity.toString(), mapVisits.toString(), src("plan-model.js"), src("plan-route.js"), src("PlanController.js"),
      'if (cfg.mode === "plan" && !context.action) PlanController(); else if (aiws.context.config.mode === "bar" && !aiws.context.action) { (function(openDay){', src("bar.js"),
      '})(openDay); } else { mount(); }'].join("\n"),
  };
  const build = await rpc(base, "ext.build", { workspace_id: ws, id_seed: TEMPLATE.id,
    files: Object.entries(source).map(([name, text]) => ({ name, base64: new TextEncoder().encode(text).toBase64() })) });
  if (typeof build.def_entity_id !== "string") throw new Error(JSON.stringify(build));
  definition = build.def_entity_id;
  const { images, art, palettes } = await tripArt();
  const assets: Op[] = [];
  const guide = await new Deno.Command("ffmpeg", { args: ["-v", "error", "-f", "lavfi", "-i",
    "color=c=0xfaf3df:s=96x96,drawbox=x=4:y=4:w=88:h=88:color=0x739588:t=2,drawbox=x=8:y=8:w=80:h=80:color=0xc2ae7d:t=1",
    "-frames:v", "1", "-c:v", "libwebp", "-lossless", "1", "-bitexact", "-f", "webp", "-"] }).output();
  if (!guide.success) throw new Error(new TextDecoder().decode(guide.stderr));
  images.set("art-guide", { bytes: guide.stdout, width: 96, height: 96 });
  const bucket_id = "user/aiworkspace/author/assets";
  for (const [id, { bytes, width, height }] of images) {
    const key = `upload/${id}.webp`;
    const response = await fetch(`${nfs}/bucket/v1/${bucket_id}/${key}`, { method: "PUT", body: bytes.slice() });
    if (!response.ok) throw new Error(`${id}: ${await response.text()}`);
    const { obj_id } = await response.json();
    const imported = await rpc(base, "asset.import_object", { workspace_id: ws, bucket_id, key });
    if (!obj_id || imported.object_id !== obj_id || imported.media_type !== "image/webp" || imported.size !== bytes.length) throw new Error(`${id}: import failed`);
    assets.push({ op: "entity.create", entity_id: id, type_id: "buckyos.asset-ref", name: id, parent_id: "trip-art",
      order_key: assets.length < 24 ? String.fromCharCode(98 + assets.length) : "z" + assets.length + "h",
      payload: { object_id: obj_id, file_name: id + ".webp", image: { width, height } } });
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
  const r = await rpc(base, "ext.export_template", { workspace_id: ws, surfaces: PAGES.map((p) => p.id), data: ["trip-art"], template: { ...TEMPLATE, meta: { topic: "travel", migration, setup }, data: DATA,
    schemas: [{ ...JSON.parse(src("schemas/team-trip.json")), "x-buckyos:creation": creation },
      ...["party", "place", "date-range"].map(id => JSON.parse(src("schemas/" + id + ".json")))] } });
  const ids = r.controls as string[];
  const files = new Map<string, Uint8Array>();
  for (const f of r.files as { path: string; base64: string }[]) files.set(f.path, Uint8Array.from(atob(f.base64), (c) => c.charCodeAt(0)));
  if (![...files.keys()].includes(`templates/${TEMPLATE.id}/permissions.json`)) throw new Error("the export carries no permission design");
  const manifest = { manifest_version: 7, purpose: "aiws", host_api: {} as Op, controls: [] as Op[], workspace_templates: [r.template as Op] };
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
  let cause: unknown;
  for (let i = 0; i < 300; i++) {
    try {
      const response = await fetch(url);
      await response.body?.cancel();
      if (response.ok || response.status === 404) return;
    } catch (error) { cause = error; }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`${bin} did not start`, { cause });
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
    const requires = item.requires as { controls: string[]; host_api: Op };
    if (manifest.controls.length !== 1 || requires.controls.length !== 1 || requires.controls[0] !== manifest.controls[0].ident ||
        requires.host_api.html !== 8 || manifest.host_api.html !== 8 || [...files.keys()].filter(k => k.includes("/schemas/")).length !== 4) {
      throw new Error("Incomplete extension export");
    }
    const appPath = at("app.json");
    const app = JSON.parse(await Deno.readTextFile(appPath));
    if (before !== null && JSON.stringify(before) !== JSON.stringify(manifest)) {
      const [major, minor, patch] = String(app.version).split(".").map(Number);
      app.version = `${major}.${minor}.${patch + 1}`;
    }
    const stage = await Deno.makeTempDir({ dir: fileURLToPath(HERE), prefix: ".export-" });
    const entries = ["templates", "controls", "aiws-manifest.json", "app.json"];
    const backed: string[] = [], placed: string[] = [];
    try {
      for (const [path, bytes] of files) {
        await Deno.mkdir(stage + "/" + path.slice(0, path.lastIndexOf("/")), { recursive: true });
        await Deno.writeFile(stage + "/" + path, bytes);
      }
      for (const [file, value] of [["aiws-manifest.json", manifest], ["app.json", app]] as const) {
        await Deno.writeTextFile(stage + "/" + file, JSON.stringify(value, null, 2) + "\n");
      }
      for (const name of entries) {
        try {
          await Deno.rename(at(name), stage + "/old-" + name);
          backed.push(name);
        } catch (e) { if (!(e instanceof Deno.errors.NotFound)) throw e; }
        await Deno.rename(stage + "/" + name, at(name));
        placed.push(name);
      }
    } catch (error) {
      for (const name of placed) await Deno.rename(at(name), stage + "/" + name);
      for (const name of backed) await Deno.rename(stage + "/old-" + name, at(name));
      throw error;
    } finally {
      await Deno.remove(stage, { recursive: true });
    }
    console.log(JSON.stringify({ version: app.version, template: { id: item.id, digest: item.digest } }));
  } finally {
    for (const server of servers.reverse()) {
      try { server.kill("SIGKILL"); } catch (error) {
        if (!(error instanceof Deno.errors.BadResource)) console.warn(error);
      }
      await server.status;
    }
    await Deno.remove(tmp, { recursive: true }).catch(() => undefined);
  }
}

if (import.meta.main) await main();
