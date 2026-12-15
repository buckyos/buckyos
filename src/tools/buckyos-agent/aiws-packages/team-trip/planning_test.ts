import assert from "node:assert/strict";
import { isSubactivity, mapVisits } from "../../../../frame/aiworkspace/controls/map.ts";
import { stopFields } from "./src/overview.ts";

const src = (file: string) => Deno.readTextFileSync(new URL("./src/" + file + ".js", import.meta.url));
const host = {
  locale: "zh",
  context: { config: { stop_fields: stopFields }, principal: "bob", did: "did:bns:bob" },
  bindings: { stops: { entity_id: "plan" }, places: { entity_id: "places" }, choices: { entity_id: "choices" } },
};
const model = new Function("aiws", [src("pages"), src("planning"), isSubactivity.toString(), mapVisits.toString(), src("plan-model"),
  "return {checkPlan, matchMember, scopedCurrent, localRef, chosenRows, plannedTime, planDays, planSelection, planMembers, planProjection, planPlacesTab, planPlacePhotos}",
].join("\n"));
const { checkPlan, matchMember, scopedCurrent, localRef, chosenRows, plannedTime, planDays, planSelection, planMembers, planProjection, planPlacesTab, planPlacePhotos } = model(host);

const row = (record_id: string, values: object) => ({ record_id, values: { date: "D1", audience: "all", ...values } });
const places = [
  row("home", { lat: 0, lon: 0, category: "lodging" }),
  row("park", { lat: 1, lon: 0, end_lat: 2, end_lon: 0 }),
  row("dinner", { lat: 3, lon: 0 }),
];
const groups = [{ group_id: "a", member: true, members: null }, { group_id: "b", member: true, members: ["bob"] }];
const place = (id: string) => localRef("places", id);
type Issue = { kind: string; label: string; row: { record_id: string } };

Deno.test("filter context, duplicate visits and unresolved choices do not create another stop", () => {
  const a = row("a", { choice: localRef("choices", "lunch") });
  const b = row("b", { choice: localRef("choices", "lunch") });
  const c = { ...row("c", {}), tree: { context: true } };
  assert.deepEqual(chosenRows([a, b, c], []), []);
  assert.deepEqual(chosenRows([b, a, c, a], [row("lunch", { selected: localRef("stops", "a") })]), [a]);
});

Deno.test("a narrower activity view checks the whole branch and keeps handwritten time order without D0", () => {
  const rows = [
    row("wake", { kind: "wake", place: place("home"), time: "15:00" }),
    row("walk", { kind: "transport", method: "walking", origin: place("home"), destination: place("park"), audience: "members", group_ids: ["a"] }),
    row("other", { audience: "members", group_ids: ["b"] }),
    row("park", { place: place("park"), time: "09:00" }),
    row("dinner", { kind: "meal", place: place("dinner") }),
  ];
  const copy = structuredClone(rows);
  const issues: Issue[] = checkPlan(rows, [], places, groups, {}, { group: "a", kind: "meal", tag: "food" });
  assert.deepEqual(issues.map(i => [i.kind, i.row.record_id]), [["walk", "walk"], ["conflict", "park"], ["sleep", "dinner"], ["gap", "dinner"]]);
  assert.match(issues[1].label, /360 min/);
  assert.deepEqual(rows, copy);
});

Deno.test("appointments in two zones include intervening durations and handle nonexistent local times", () => {
  const rows = [
    row("a", { time: "08:00", duration_min: 45, start_tz: "Asia/Tokyo" }),
    row("b", { duration_min: 30 }),
    row("c", { time: "08:00", start_tz: "Asia/Shanghai" }),
  ];
  const issues: Issue[] = checkPlan(rows, [], [], [], { start_date: "2027-03-10" });
  assert.match(issues.find(i => i.kind === "conflict")!.label, /15 min/);
  assert.equal(plannedTime({ date: "2026-03-08", time: "02:30" }, null, "America/New_York"), null);
  assert.equal(plannedTime({ date: "2026-03-08", time: "08:00" }, null, "invalid"), null);
});

Deno.test("known memberships, pending identities and explicit current precedence", () => {
  assert.equal(matchMember({ audience: "members", group_ids: ["a"] }, "did:bns:bob", groups), true);
  assert.equal(matchMember({ audience: "members", group_ids: ["a"] }, "other", groups), false);
  assert.equal(matchMember({ audience: "pending", members: ["bob"] }, "bob", groups), false);
  const scope = (scope_type: string, scope_id: string) => row(scope_id, { scope_type, scope_id, item: localRef("stops", scope_id) });
  const all = scope("all", "all"), a = scope("group", "a"), b = scope("group", "b"), mine = scope("member", "did:bns:bob");
  assert.deepEqual(scopedCurrent([all, a, b, mine], groups, host.context.did), [mine]);
  assert.deepEqual(scopedCurrent([all, a, b, mine], groups, null), [a, b]);
  assert.deepEqual(scopedCurrent([all, a, b, mine], [], null), [all]);
  assert.deepEqual(scopedCurrent([row("all", { item: null })], [], null), []);
});

Deno.test("the controller intersects route and personal filters without changing tree order", () => {
  const all = row("a", { date: "2027-03-25", kind: "visit" });
  const mine = row("b", { audience: "members", members: ["bob"], kind: "visit" });
  const rows = [mine, row("c", { kind: "meal" }), all, row("d", { date: "", kind: "visit" })];
  const days = planDays(rows, { start_date: "2027-03-24", end_date: "2027-03-26" });
  assert.deepEqual(days.keys, ["D0", "D1", "D2"]);
  const routes = [row("sights", { filter: { kind: "visit" } })];
  const fields = [{ field_id: "kind", options: [{ option_id: "visit" }] }];
  const select = (query: object) => planSelection(rows, query, routes, groups, fields, [], [], days);
  assert.deepEqual(select({ day: "D1", route: "sights", member: host.context.did }), [mine, all]);
  assert.deepEqual(select({ day: "D1", route: "sights", member: "alice" }), [all]);
  assert.deepEqual(select({ day: "none" }), [rows[3]]);
  assert.deepEqual(select({ route: "missing" }), []);
});

Deno.test("daily badges restart while visit focus identifies the whole trip and never counts a child", () => {
  const rows = [
    row("first", { date: "D0", place: place("home") }),
    row("child", { date: "D0", place: place("park"), parent: localRef("stops", "first") }),
    row("park", { date: "2027-03-25", place: place("park") }),
    row("ride", { kind: "transport", origin: place("park"), destination: place("dinner") }),
    row("dinner", { place: place("dinner") }),
    row("later", { date: "", place: place("home") }),
  ];
  const days = planDays(rows, { start_date: "2027-03-24" });
  const { visits, numbers, visible } = planProjection(rows, { day: "D1" }, [], [], [], places, [], days);
  assert.deepEqual(visible, rows.slice(2, 5));
  assert.deepEqual(visits.map(({ day, dayNumber, number }: { day: string; dayNumber: number; number: number }) => [day, dayNumber, number]),
    [["D0", 1, 1], ["D1", 1, 2], ["D1", 2, 3], ["none", 1, 4]]);
  assert.deepEqual(numbers.get("ride"), [2, 3]);
  assert.equal(numbers.has("child"), false);
});

Deno.test("the places tab keeps unselected alternatives, child locations and other days apart from personal filters", () => {
  const locations = [
    row("a", { title: "艺术馆", lat: 0, lon: 0, cover: { entity_id: "cover" }, category: "sight", address: "美术街 7 号", note: "艺术馆\n周一闭馆", tags: ["周一闭馆", "美术"] }),
    row("b", { title: "庭院", lat: 0.1, lon: 1.2, address: "庭院", tags: "花园" }),
    row("c", { title: "旅店", lat: 2, lon: 3, category: "lodging", candidate: true, ext: { area: "城西" } }),
    row("d", { title: "咖啡店", category: "food" }),
    row("e", { title: "广场", lat: 91, lon: 0 }),
    row("f", { title: "车站" }),
  ];
  const choice = localRef("choices", "evening");
  const rows = chosenRows([
    row("tour", { place: place("a") }),
    row("tour2", { place: place("a") }),
    row("walk", { parent: localRef("stops", "tour"), kind: "transport", origin: place("a"), destination: place("b") }),
    row("stay", { choice, place: place("c") }),
    row("drink", { choice, place: place("d"), date: "D2", audience: "members", members: ["alice"] }),
    row("return", { date: "D2", place: place("a") }),
    row("ride", { date: "", kind: "transport", destination: place("f") }),
  ], [row("evening", { selected: localRef("stops", "drink") })]);
  const days = planDays(rows, {});
  const { visible, colors } = planProjection(rows, { day: "D1", member: "bob" }, [], [], [], locations, [], days);
  assert.equal(visible.length, 3);
  const photos = new Map([["a", "art.png"], ["b", "garden.jpg"]]);
  const { filters, nodes } = planPlacesTab(locations, rows, days, colors, photos);
  const [art, garden, hotel, cafe, square, station] = nodes;
  assert.equal(nodes.length, locations.length);
  assert.deepEqual(filters.map((f: { title: string }) => f.title), ["全部", "全部分类", "全部日期"]);
  assert.deepEqual(filters[0].options, [{ id: "status-planned", title: "大纲内" }, { id: "status-unplanned", title: "大纲外" }]);
  assert.deepEqual(filters[2].options, [
    { id: "day-D1", title: "D1" }, { id: "day-D2", title: "D2" }, { id: "day-none", title: "日期未定" },
  ]);
  assert.deepEqual(art, {
    id: "place-a", title: "艺术馆", lines: ["景点", "美术街 7 号"], disabled: false, image: { binding: "places", record: "a", field: "cover" },
    tags: ["status-planned", "category-sight", "day-D1", "day-D2"],
    marks: [{ label: "D1", color: colors.D1 }, { label: "D2", color: colors.D2 }],
  });
  assert.deepEqual(garden.tags, ["status-unplanned", "category-none", "day-D1"]);
  assert.deepEqual(garden.marks, [{ label: "D1", color: colors.D1 }]);
  assert.deepEqual(garden.image, { binding: "photos", member: "garden.jpg" });
  assert.deepEqual(garden.lines, ["子活动 · 未分类", "花园"]);
  assert.deepEqual(hotel.lines, ["候选 · 住宿 · 城西"]);
  assert.deepEqual(hotel.tags, ["status-unplanned", "category-lodging"]);
  assert.deepEqual(cafe.tags, ["status-planned", "category-food", "day-D2"]);
  assert.equal(cafe.disabled, true);
  assert.match(cafe.lines[0], /暂无坐标/);
  assert.equal(square.disabled, true);
  assert.deepEqual(square.image, { binding: "places", record: "e", field: "cover" });
  assert.deepEqual(station.marks, [{ label: "日期未定", color: colors.none }]);
  assert.deepEqual(station.tags, ["status-planned", "category-none", "day-none"]);
  const english = model({ ...host, locale: "en" }).planPlacesTab([], [], days, colors);
  assert.equal(english.title, "Places");
  assert.equal(english.empty, "No places yet");
  assert.deepEqual(english.filters[0].options.map((o: { title: string }) => o.title), ["In outline", "Other"]);
});

Deno.test("album images match an explicit place or a single unambiguous activity location", () => {
  const item = (id: string) => localRef("stops", id);
  const rows = [
    row("tour", { place: place("a") }),
    row("walk", { kind: "transport", origin: place("b"), destination: place("c") }),
    row("child", { parent: item("tour"), place: place("d") }),
  ];
  const image = { kind: "file", media: "image" };
  const photos = planPlacePhotos(rows, {
    "cover.heic": { ...image, link: { place: place("a") } },
    "artist.jpg": { ...image, link: { item: item("tour") } },
    "walking.png": { ...image, link: { item: item("walk") } },
    "garden.webp": { kind: "file", media_type: "image/webp", link: { item: item("child") } },
    "wrong-place.jpg": { ...image, link: { place: item("tour"), item: item("child") } },
    "foreign.jpg": { ...image, link: { item: place("walk") } },
    "movie.mov": { kind: "file", media: "video", link: { place: place("e") } },
    "road.heic": { ...image, link: { item: item("walk"), place: place("c") } },
    "station.jpeg": { ...image, place: "f" },
  });
  assert.deepEqual(photos, new Map([["a", "artist.jpg"], ["c", "road.heic"], ["d", "garden.webp"], ["f", "station.jpeg"]]));
});

Deno.test("an individual marker supersedes group and team defaults, including for the current viewer", () => {
  const roster = [row("a", { title: "Alice", user_id: "alice" }), row("b", { title: "Bob", user_id: "bob" })];
  const pointers = [["all", "all", "meal"], ["group", "b", "tea"], ["member", host.context.did, "park"]]
    .map(([scope_type, scope_id, id]) => row(id, { scope_type, scope_id, item: localRef("stops", id) }));
  const { members, people } = planMembers(roster, pointers, groups, pointers);
  assert.equal(members.length, 2);
  assert.equal(members[0].me, true);
  assert.deepEqual(people.get("park"), [members[0]]);
  assert.deepEqual(people.get("meal"), [members[1]]);
  assert.equal(people.has("tea"), false);
});
