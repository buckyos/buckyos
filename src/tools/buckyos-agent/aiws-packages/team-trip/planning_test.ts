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
  "return {checkPlan, matchMember, scopedCurrent, localRef, chosenRows, plannedTime, planDays, planDayInfo, planSelection, planMembers, planProjection, planPlacesTab, planPlacePhotos, planPlaceDetail}",
].join("\n"));
const { checkPlan, matchMember, scopedCurrent, localRef, chosenRows, plannedTime, planDays, planDayInfo, planSelection, planMembers, planProjection, planPlacesTab, planPlacePhotos, planPlaceDetail } = model(host);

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

Deno.test("day titles override flights and group outings without changing the theme or special views", () => {
  const rows = [
    row("park", { date: "2026-12-20", kind: "visit", group_ids: ["a", "b"], title: "宪法广场" }),
    row("flight", { date: "D2", kind: "transport", method: "flight", destination: place("mex") }),
  ];
  const style = { days: {
    D1: { title: "  老城漫步  " }, D2: { title: "出发" }, D3: { title: "自由活动" },
    all: { title: "忽略" }, none: { title: "忽略" },
  } };
  const summary = { start_date: "2026-12-19", end_date: "2026-12-22", style };
  const days = planDays(rows, summary);
  const byDay = Map.groupBy(rows, r => days.key(r.values.date));
  const info = (key: string) => planDayInfo({ days, summary, byDay, places: new Map([["mex", { title: "墨西哥城 MEX" }]]) }, key);
  assert.equal(info("D1").title, "老城漫步");
  assert.equal(info("D1").theme, "night");
  assert.equal(info("D2").title, "出发");
  assert.equal(info("D2").theme, "air");
  assert.equal(info("D3").title, "自由活动");
  assert.equal(info("all").title, "全部行程");
  assert.equal(info("none").title, "未安排");
  style.days.D1.title = "   ";
  style.days.D2.title = "";
  assert.equal(info("D1").title, "分组出游");
  assert.equal(info("D2").title, "飞往墨西哥城");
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
    row("a", { title: "艺术馆", lat: 0, lon: 0, cover: { entity_id: "cover" }, category: "sight", address: "美术街 7 号", note: "艺术馆\n周一闭馆",
      url: "https://maps.app.goo.gl/park?user=1", tags: ["周一闭馆", " 美术 ", "", "  ", "美术", "Art Deco"] }),
    row("b", { title: "庭院", lat: 0.1, lon: 1.2, address: "庭院", url: "https://", tags: " 花园，#美术；花园、景点 ; " }),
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
  const projection = planProjection(rows, { day: "D1", member: "bob" }, [], [], [], locations, [], days);
  const { colors } = projection;
  assert.equal(projection.visible.length, 3);
  const photos = new Map([["a", "art.png"], ["b", "garden.jpg"]]);
  const { filters, nodes } = planPlacesTab(locations, rows, days, projection, photos);
  const [art, garden, hotel, cafe, square, station] = nodes;
  assert.equal(nodes.length, locations.length);
  assert.deepEqual(filters.map((f: { title: string }) => f.title), ["全部", "全部分类", "全部日期"]);
  assert.deepEqual(filters[0].options, [{ id: "status-planned", title: "行程中" }, { id: "status-unplanned", title: "候选" }]);
  assert.deepEqual(filters[1].options, [
    { id: "category-sight", title: "景点" }, { id: "category-food", title: "餐饮" },
    { id: "category-lodging", title: "住宿" }, { id: "category-none", title: "未分类" },
    { id: "tag-周一闭馆", title: "#周一闭馆" }, { id: "tag-美术", title: "#美术" }, { id: "tag-Art Deco", title: "#Art Deco" },
    { id: "tag-花园", title: "#花园" }, { id: "tag-景点", title: "#景点" },
  ]);
  assert.deepEqual(filters[2].options, [
    { id: "day-D1", title: "D1" }, { id: "day-D2", title: "D2" }, { id: "day-none", title: "日期未定" },
  ]);
  assert.deepEqual(art, {
    id: "place-a", title: "艺术馆", lines: ["美术街 7 号"], disabled: false, image: { binding: "places", record: "a", field: "cover" },
    layout: "media", subtitle: "maps.app.goo.gl", labels: ["#周一闭馆", "#美术", "#Art Deco"],
    tags: ["status-planned", "category-sight", "tag-周一闭馆", "tag-美术", "tag-Art Deco", "day-D1", "day-D2"],
    badges: [{ label: "景点", icon: "sight" }],
    marks: [{ label: "D1-1", color: colors.D1 }, { label: "D1-2", color: colors.D1 }, { label: "D2-1", color: colors.D2 }],
  });
  assert.deepEqual(garden.tags, ["status-unplanned", "category-none", "tag-花园", "tag-美术", "tag-景点", "day-D1"]);
  assert.deepEqual(garden.marks, [{ label: "D1", color: colors.D1 }]);
  assert.deepEqual(garden.image, { binding: "photos", member: "garden.jpg" });
  assert.deepEqual(garden.lines, []);
  assert.deepEqual(garden.badges, [{ label: "未分类", icon: "none" }, { label: "子活动", icon: "branch" }]);
  assert.deepEqual(garden.labels, ["#花园", "#美术", "#景点"]);
  assert.equal(garden.subtitle, "");
  assert.deepEqual(hotel.labels, []);
  assert.deepEqual(hotel.lines, ["城西"]);
  assert.deepEqual(hotel.badges, [{ label: "住宿", icon: "lodging" }, { label: "候选", icon: "bookmark" }]);
  assert.deepEqual(hotel.tags, ["status-unplanned", "category-lodging"]);
  assert.deepEqual(cafe.tags, ["status-planned", "category-food", "day-D2"]);
  assert.deepEqual(cafe.marks, [{ label: "D2", color: colors.D2 }]);
  assert.equal(cafe.disabled, true);
  assert.match(cafe.lines[0], /暂无坐标/);
  assert.equal(square.disabled, true);
  assert.deepEqual(square.image, { binding: "places", record: "e", field: "cover" });
  assert.deepEqual(station.marks, [{ label: "日期未定-1", color: colors.none }]);
  assert.deepEqual(station.tags, ["status-planned", "category-none", "day-none"]);
  const full = planProjection(rows, {}, [], [], [], locations, [], days);
  const unfiltered = planPlacesTab(locations, rows, days, full);
  assert.equal(unfiltered.nodes[0].marks.at(-1).label, "D2-2");
  assert.equal(unfiltered.nodes[3].marks[0].label, "D2-1");
  const english = model({ ...host, locale: "en" }).planPlacesTab([], [], days, planProjection([], {}, [], [], [], [], [], days));
  assert.equal(english.title, "Places");
  assert.equal(english.empty, "No places yet");
  assert.deepEqual(english.filters[0].options.map((o: { title: string }) => o.title), ["In itinerary", "Candidate"]);
});

Deno.test("album images match an explicit place or a single unambiguous activity location", () => {
  const item = (id: string) => localRef("stops", id);
  const rows = [
    row("tour", { place: place("a") }),
    row("walk", { kind: "transport", origin: place("b"), destination: place("c") }),
    row("child", { parent: item("tour"), place: place("d") }),
  ];
  const image = { kind: "file", media: "image" };
  const album = new Map();
  const photos = planPlacePhotos(rows, {
    "cover.heic": { ...image, link: { place: place("a") } },
    "artist.jpg": { ...image, link: { item: item("tour") } },
    "walking.png": { ...image, link: { item: item("walk") } },
    "guessed.jpg": { ...image, item: "walk", place: "b" },
    "lift.jpg": { ...image, item: "walk", link: { place: place("r") } },
    "garden.webp": { kind: "file", media_type: "image/webp", link: { item: item("child") } },
    "wrong-place.jpg": { ...image, link: { place: item("tour"), item: item("child") } },
    "foreign.jpg": { ...image, link: { item: place("walk") } },
    "movie.mov": { kind: "file", media: "video", link: { place: place("e") } },
    "road.heic": { ...image, link: { item: item("walk"), place: place("c") } },
    "station.jpeg": { ...image, place: "f" },
  }, album);
  assert.deepEqual(photos, new Map([["a", "artist.jpg"], ["r", "lift.jpg"], ["c", "road.heic"], ["d", "garden.webp"], ["f", "station.jpeg"]]));
  assert.deepEqual(album, new Map([["a", ["cover.heic", "artist.jpg"]], ["r", ["lift.jpg"]], ["c", ["road.heic"]], ["d", ["garden.webp"]], ["f", ["station.jpeg"]]]));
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

Deno.test("a selected place receives only its own arrival, actions and pictures with per-day focus on repeat visits", () => {
  const locations = [
    row("station", { title: "车站" }), row("hotel", { title: "酒店", ext: { local_name: "Hotel Central" } }),
    row("park", { title: "公园", local_name: "公园" }),
  ];
  const activity = (id: string) => localRef("stops", id);
  const rows = [
    row("arrive", { date: "D0", title: "车站抵达", place: place("station") }),
    row("walk", { date: "D0", title: "步行至酒店", origin: place("station"), destination: place("hotel"), kind: "transport", method: "walking",
      time: "14:30", walk: { metres: 77777, seconds: 66666 }, duration_min: 12345 }),
    row("checkin", { date: "D0", title: "酒店入住", place: place("hotel"), time: "15:00" }),
    row("breakfast", { title: "早餐", place: place("hotel"), period: "morning" }),
    row("checkout", { title: "退房", place: place("hotel"), audience: "members", members: ["someone"] }),
  ];
  const days = planDays(rows, { start_date: "2027-12-19" });
  const trip = { days, places: new Map(locations.map((p) => [p.record_id, p.values])) };
  const project = (filters: object = {}) => planProjection(rows, filters, [], groups, [], locations, [], days);
  const scope = { groups, writable: true, mine: row("me", { item: activity("checkin") }), album: new Map([["hotel", ["a.jpg"]]]) };
  const request = {
    place: place("hotel"), focus: activity("breakfast"), number: 3, routes: [activity("walk")],
    records: rows.map(r => activity(r.record_id)),
  };
  const projection = project();
  const result = planPlaceDetail(request, trip, projection, scope);
  assert.deepEqual(result.titleLines, ["Hotel Central", "D0 · 12月19日 / D1 · 12月20日"]);
  assert.deepEqual(result.badge, { text: "1", color: projection.colors.D1 });
  assert.deepEqual(result.cornerImage, { stamp: true, angle: -12 });
  assert.deepEqual(result.photos, ["a.jpg"]);
  assert.equal(result.onMore, true);
  assert.deepEqual(result.actions.map((a: { id: string }) => a.id), ["set", "clear"]);
  assert.deepEqual(result.actions[0].targets.map((a: { record: object }) => a.record), ["breakfast", "walk", "checkin"].map(activity));
  assert.equal(result.tabs[0].title, "行程");
  const timeline = result.tabs[0].rows;
  assert.deepEqual(timeline.map((r: { title: string }) => r.title), [
    "D0 · 12月19日 · 第 2 站", "步行至酒店", "酒店入住", "D1 · 12月20日 · 第 1 站", "早餐", "D1 · 12月20日 · 第 2 站", "退房",
  ]);
  assert.equal(timeline[1].subtitle, "车站 → 酒店");
  assert.deepEqual(timeline[1].route, activity("walk"));
  assert.equal(timeline[1].time, "14:30");
  assert.equal(timeline[4].time, "上午");
  assert.deepEqual(timeline.filter((r: { active: boolean }) => r.active).map((r: { record: object }) => r.record), [activity("breakfast")]);
  assert.doesNotMatch(JSON.stringify(result), /车站抵达|77777|66666|12345/);
  const d0 = planPlaceDetail(request, trip, project({ day: "D0" }), { ...scope, mine: undefined });
  assert.deepEqual(d0.titleLines, ["Hotel Central", "D0 · 12月19日"]);
  assert.deepEqual(d0.badge, { text: "2", color: projection.colors.D0 });
  assert.equal(d0.actions.length, 1);
  assert.deepEqual(d0.actions[0].targets.map((a: { label: string }) => a.label), ["步行至酒店", "酒店入住"]);
  const first = planPlaceDetail({ ...request, place: place("station") }, trip, projection, scope);
  assert.deepEqual(first.actions[0].targets, [{ label: "车站抵达", record: activity("arrive") }]);
  assert.deepEqual(first.photos, []);
  assert.doesNotMatch(JSON.stringify(first), /步行至酒店|酒店入住/);
  const candidate = planPlaceDetail({ ...request, place: place("park") }, trip, projection, scope);
  assert.deepEqual(candidate.titleLines, []);
  assert.equal(candidate.actions, undefined);
  assert.equal(candidate.tabs, undefined);
  assert.equal(candidate.badge, undefined);
  const restricted = planPlaceDetail({ ...request, records: [activity("breakfast")] }, trip, projection, scope);
  assert.deepEqual(restricted.actions[0].targets, [{ label: "早餐", record: activity("breakfast") }]);
  const guest = planPlaceDetail({ ...request, canCommit: true }, trip, projection, { ...scope, writable: false });
  assert.equal(guest.actions, undefined);
  assert.deepEqual(guest.tabs, result.tabs);
  const readOnlyBar = planPlaceDetail({ ...request, canCommit: false }, trip, projection, scope);
  assert.equal(readOnlyBar.actions, undefined);
  assert.deepEqual(readOnlyBar.tabs, result.tabs);
  assert.deepEqual(planPlaceDetail({ ...request, canCommit: true }, trip, projection, scope), result);
  assert.deepEqual(planPlaceDetail({ ...request, place: activity("hotel") }, trip, projection, scope), {});
});

Deno.test("a directly connected transit arrival is context for the last walk, never a target", () => {
  const rows = [
    row("train", { title: "地铁 1 号线", time: "16:15", kind: "transport", origin: place("museum"), destination: place("station") }),
    row("walk", { title: "步行至酒店", kind: "transport", origin: place("station"), destination: place("hotel"), method: "walking" }),
    row("stay", { title: "酒店入住", place: place("hotel") }),
  ];
  const days = planDays(rows, {});
  const trip = { days, places: new Map([["hotel", { title: "酒店" }], ["station", { title: "车站" }]]) };
  const project = (items: object[]) => {
    const projection = planProjection(items, {}, [], groups, [], [], [], days);
    const request = { place: place("hotel"), records: ["walk", "stay"].map(id => localRef("stops", id)), routes: [] };
    return planPlaceDetail(request, trip, projection, { groups, writable: true });
  };
  const detail = project(rows);
  assert.deepEqual(detail.tabs[0].rows[1], { title: "地铁 1 号线", subtitle: "车站", time: "16:15" });
  assert.deepEqual(detail.actions[0].targets.map((t: { label: string }) => t.label), ["步行至酒店", "酒店入住"]);
  const interrupted = project([rows[0], row("visit", { title: "参观车站", place: place("station") }), ...rows.slice(1)]);
  assert.doesNotMatch(JSON.stringify(interrupted), /地铁|参观车站/);
});
