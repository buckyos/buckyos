export const stopFields = {
  title: "title", date: "date", time: "time", period: "period", duration_min: "duration_min",
  place: "place", location_text: "location_text", choice: "choice", selected: "selected",
  timezone: "start_tz", tags: "tags", period_hours: { morning: 6, noon: 12, afternoon: 13, evening: 18, night: 22 },
  view_order: true, origin: "origin", destination: "destination", kind: "kind", segment_kind: "transport",
  method: "method", method_modes: { "步行": "walking", "驾车": "driving", "骑行": "bicycling", "公交": "transit" }, path: "path", walk: "walk", walk_asset: "walk_asset", exit_lat: "end_lat", exit_lon: "end_lon",
  audience: "audience", group_ids: "group_ids", members: "members", all_value: "all",
  route_param: "route", route_color: "color", default_color: "#214878", order_label: "仅示意顺序",
};

export const params = {
  embedded: true,
  definitions: [
    { id: "day", title: "行程日", type: "date", default: "all", all_value: "all", empty_value: "none", expose: true },
    { id: "member", title: "成员", type: "person", all_value: "", expose: true },
    { id: "group", title: "分组", type: "text", all_value: "", expose: true },
    { id: "route", title: "旅游路线", type: "text", all_value: "", expose: true },
    { id: "tag", title: "地点标签", type: "text", all_value: "", expose: true },
    { id: "kind", title: "活动类型", type: "select", all_value: "", expose: true },
    { id: "activity", title: "活动标签", type: "select", all_value: "", expose: true },
    { id: "saved_tag", title: "路线地点标签", type: "text", all_value: "" },
  ],
};

const include = { field: "audience", value: "all", otherwise: "members" };
const presets = {
  identities: { source: { entity_id: "roster" }, principal: "user_id", did: "did" },
  source: { entity_id: "trip_routes" }, table: { entity_id: "plan" }, param: "route", field: "filter",
  rules: {
    day: { field: "date", empty: "none", saved_only: true },
    group: { field: "group_ids", operator: "has_any", group: true, include },
    member: { field: "members", groups_of: "group_ids", include },
    kind: { field: "kind", option: true },
    activity: { field: "activity_tags", operator: "has_any", option: true },
    tag: { field: "effective_place", lookup_tokens: "tags", param: "saved_tag" },
    legacy_route: { field: "route", saved_only: true },
  },
};
export const active = { op: "or", args: [
  { op: "cmp", field_id: "choice", operator: "is_empty" },
  { op: "cmp", field_id: "chosen", operator: "eq", value: "yes" },
] };
export const filter = { op: "and", args: [
  active,
  { op: "cmp", field_id: "date", operator: "eq", value: { $param: "day" } },
  { op: "cmp", field_id: "effective_place", operator: "in", value: { $param: "tag", lookup_tokens: "tags" } },
] };

export const byDate = [{ field_id: "date", direction: "asc" }];
export const mapConfig = { day: { $param: "day" }, stop_fields: stopFields };
export const tableConfig = { tree_date_field: "date", stop_fields: stopFields, filter_presets: presets, empty_text: "当天没有安排" };
export const planQuery = { entity_id: "plan", selector: { kind: "table_query", tree: true, sorts: byDate, filter } };
