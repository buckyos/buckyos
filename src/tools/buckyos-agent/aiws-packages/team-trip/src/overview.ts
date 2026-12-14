export const stopFields = {
  title: "title", date: "date", time: "time", period: "period", duration_min: "duration_min", order: "order",
  route: "route", place: "place", location_text: "location_text", choice: "choice", selected: "selected",
  timezone: "start_tz", tags: "tags", period_hours: { morning: 6, noon: 12, afternoon: 13, evening: 18, night: 22 },
};

export const params = {
  embedded: true,
  definitions: [
    { id: "day", title: "行程日", type: "date", default: "all", all_value: "all", empty_value: "none", expose: true },
    { id: "member", title: "成员", type: "person", all_value: "", expose: true },
    { id: "group", title: "分组", type: "text", all_value: "", expose: true },
    { id: "route", title: "路线", type: "text", all_value: "", expose: true },
    { id: "tag", title: "标签", type: "text", all_value: "", expose: true },
  ],
};

const eq = (field_id: string, value: string | { $param: string }) => ({ op: "cmp", field_id, operator: "eq", value });
const include = (id: string, field: string, common: string) => ({
  op: "or", when: { $param: id }, args: [eq(field, common), eq(id === "member" ? "members" : id, { $param: id })],
});

export const filter = {
  op: "and",
  args: [
    eq("date", { $param: "day" }),
    include("group", "group", "共同"),
    include("member", "audience", "all"),
    eq("route", { $param: "route" }),
    { op: "cmp", field_id: "place", operator: "in", value: { $param: "tag", lookup_tokens: "tags" } },
  ],
};

export const mapConfig = { day: { $param: "day" }, stop_fields: stopFields };
export const tableConfig = { stop_fields: stopFields, stop_order: true, empty_text: "当天没有安排" };
export const viewBinding = { entity_id: "plan", selector: { kind: "table_view", cell_id: "overview-table" } };
