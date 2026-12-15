import assert from "node:assert/strict";

const src = (file: string) => Deno.readTextFileSync(new URL("./src/" + file + ".js", import.meta.url));
const host = {
  locale: "zh",
  context: { config: {}, principal: "bob", did: "did:bns:bob" },
  bindings: { stops: { entity_id: "plan" }, places: { entity_id: "places" }, choices: { entity_id: "choices" } },
};
const { checkPlan, matchMember, scopedCurrent, localRef, chosenRows, plannedTime, planDays, planSelection, planMembers } = new Function(
  "aiws", src("pages") + "\n" + src("planning") + "\n" + src("plan-model") + "\nreturn {checkPlan, matchMember, scopedCurrent, localRef, chosenRows, plannedTime, planDays, planSelection, planMembers}",
)(host);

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
