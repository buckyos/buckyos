import assert from "node:assert/strict";

const source = ["labels", "pages", "planning", "bookings", "organize", "panel", "adoption"]
  .map(name => Deno.readTextFileSync(new URL("./src/" + name + ".js", import.meta.url))).join("\n");
const run = new Function("aiws", "document", source + "\nreturn { allRows, draftForBudget, estimateBudget, pricingRequest, adoptDraft, archivePlan }");
const row = (record_id: string, values: Record<string, unknown>, rev = 1) => ({
  record_id, values, rev, revs: Object.fromEntries(Object.keys(values).map(k => [k, rev])),
});
type Row = ReturnType<typeof row>;
type Edit = { field_id: string; record_id: string; value: unknown };
type Op = { op: string; source_id: string; records?: Row[]; values?: Edit[] };
const ref = (entity_id: string, record_id: string) => ({ entity_id, version: { mode: "live_head" }, selector: { kind: "table_record", record_id } });

function fixture(accounting = "on") {
  const tables: Record<string, Row[]> = {
    trip: [row("summary", { title: "秋游", status: "preparing", team_size: "6", currency: "USD", accounting, timezone: "Asia/Tokyo" })],
    outlines: [row("a", { title: "河岸" })],
    drafts: [row("a1", { title: "A1", outline: "a", style: { colors: { D1: "#006655" } } }), row("a2", { title: "A2", outline: "a" })],
    draft_plan: [
      row("hotel", { title: "旅馆", kind: "lodging", date: "D0", draft: "a1", needs_booking: true, chosen: "no" }),
      row("museum", { title: "博物馆", kind: "visit", date: "D1", time: "10:15", draft: "a1", needs_booking: true }),
      row("lunch", { title: "午餐", kind: "meal", draft: "a1", date: "D1", parent: ref("draft_plan", "museum"), choice: ref("draft_choices", "food") }),
      row("other", { title: "午餐", kind: "meal", draft: "a1", date: "D1", choice: ref("draft_choices", "food"), needs_booking: true }),
      row("second", { title: "旅馆", kind: "lodging", draft: "a2", date: "D0" }),
    ],
    draft_choices: [row("food", { title: "餐食", draft: "a1", selected: ref("draft_plan", "lunch") })],
    places: [], choices: [], stops: [], bookings: [], current: [], coverage: [], footprints: [], quotes: [], budgets: [], plan_history: [],
    todos: [row("tickets", { title: "买票", status: "done" }), row("hotel", { title: "订房", status: "todo" }),
      row("mine", { title: "手记", status: "doing", assignee: ["me"] })],
  };
  const calls: { operations: Op[]; guards: { target: { entity_id: string }; expect: { rev: number } }[] }[] = [];
  const host = {
    locale: "zh", context: { config: { overview: { entity_id: "overview" }, start_on_adoption: false }, manage: true, surface_id: "prep" }, bindings: Object.fromEntries(Object.keys(tables).map(entity_id => [entity_id, { entity_id }])),
    home: "prep",
    input: (name: string) => ({ records: () => tables[name] }),
    read: (entity_id: string) => ({ entity_id, content_rev: 23,
      content: { payload: { config: { default_surface: host.home } }, key_revs: { "p:config.default_surface": 17 },
        fields: (entity_id === "bookings" && accounting === "on" ? ["currency", "quote", "billing"] : ["title", "date", "time", "from_draft"]).map(field_id => ({ field_id })) } }),
    outcome: "accepted", confirmed: true, notices: [] as string[], events: [] as string[],
    outline: () => [{ kind: "surface", entity_id: "trip-day-1", title: "手册" }],
    emit: (event: string) => host.events.push(event),
    notify: (text: string) => host.notices.push(text),
    confirm: (text: string) => { host.notices.push(text); return host.confirmed; },
    submit: (operations: Op[], _label: string, guards: typeof calls[number]["guards"]) => {
      calls.push({ operations, guards });
      return { status: host.outcome };
    },
  };
  const api = run(host, { getElementById: () => ({}) });
  for (const [name, values] of Object.entries(tables)) api.allRows.set(name, values);
  for (const [i, draft] of ["a1", "a2"].entries()) {
    const budget = "b" + i;
    tables.budgets.push(row(budget, { title: budget, draft, people: 6, currency: "USD", limit: 6000, complete: true, version: api.draftForBudget(draft).version }));
    for (const [j, quote] of [2400, i ? 1920 : 1440, i ? 360 : 540, 300, 1200].entries()) {
      const hotel = j === 1;
      tables.quotes.push(row(budget + j, { title: "费用 " + j, budget, status: "to-book", quote, needs_booking: hotel, kind: hotel ? "lodging" : "other",
        ...(hotel ? { date: "D0", nights: 4, items: [i ? "second" : "hotel"] } : {}) }));
    }
  }
  const scope = api.draftForBudget("a1");
  const estimate = (i = 0) => api.estimateBudget(tables.budgets[i], api.draftForBudget("a" + (i + 1)));
  const adopt = (withBudget = true) => api.adoptDraft(tables.drafts[0], scope, withBudget ? estimate() : null, "2027-11-06", "Asia/Tokyo");
  const op = (name: string) => calls[0].operations.filter(o => o.source_id === name);
  const inserts = (name: string) => op(name).filter(o => o.op === "table.insert_records").flatMap(o => o.records!);
  const edits = (name: string) => op(name).flatMap(o => o.values || []);
  return { api, host, tables, calls, scope, estimate, adopt, inserts, edits, op };
}

Deno.test("F01 F02 • group totals, exclusions, missing prices and currencies are scoped to the estimate", () => {
  const { tables, estimate } = fixture();
  assert.deepEqual(estimate().sums, [{ currency: "USD", amount: 5880, average: 980, balance: 120, known: 5, missing: 0 }]);
  assert.deepEqual(estimate(1).sums, [{ currency: "USD", amount: 6180, average: 1030, balance: -180, known: 5, missing: 0 }]);
  tables.quotes.push(...[
    { quote: 1440, billing: "included", parent: "b01" }, { quote: 2000, billing: "summary" }, { quote: 0 }, {}, { quote: 1200, currency: "jpy" },
  ].map((v, i) => row("more" + i, { budget: "b0", status: "to-book", ...v })));
  assert.deepEqual(estimate().sums, [
    { currency: "USD", amount: 5880, average: 980, balance: null, known: 6, missing: 1 },
    { currency: "JPY", amount: 1200, average: 200, balance: null, known: 1, missing: 0 },
  ]);
  tables.quotes[0].values.items = ["second"];
  assert.equal(estimate().usable, false);
});

Deno.test("F03 • frozen request excludes inactive alternatives. Only changes to this draft invalidate its estimate", () => {
  const { api, tables, scope, estimate } = fixture("off");
  const input = api.pricingRequest(scope, "六人，含机票");
  assert.deepEqual(input.plan.map((r: Row) => r.record_id), ["hotel", "museum", "lunch"]);
  assert.equal(input.notes, "六人，含机票");
  tables.draft_plan.at(-1)!.rev++;
  assert.equal(estimate().usable, true);
  tables.draft_plan.splice(1, 1);
  assert.equal(estimate().stale, true);
  assert.equal(estimate().usable, false);
  assert.equal(estimate().sums[0].amount, 5880);
});

Deno.test("A01 A03 • optional estimate, stable group/parent references, dated execution tasks and manual progress", async () => {
  const { adopt, tables, inserts, edits, calls, host } = fixture();
  const before = structuredClone(tables);
  await adopt(false);
  assert.equal(calls.length, 1);
  assert.deepEqual(host.events, ["preview"]);
  assert.deepEqual(tables, before);
  const stops = inserts("stops");
  assert.equal(stops.length, 4);
  const chosen = inserts("choices")[0];
  assert.deepEqual(chosen.values.selected, ref("stops", stops[2].record_id));
  assert.deepEqual(stops[2].values.choice, ref("choices", chosen.record_id));
  assert.deepEqual(stops[2].values.parent, ref("stops", stops[1].record_id));
  assert.equal(stops[1].values.time, "10:15");
  assert(!("chosen" in stops[0].values || "draft" in stops[0].values));
  assert.deepEqual(inserts("bookings"), []);
  assert.deepEqual(edits("todos"), []);
  assert.deepEqual(inserts("todos").map(r => r.values.due), ["D0", "D1"]);
  assert.deepEqual(inserts("todos")[0].values.parent, ref("todos", "hotel"));
  const summary = Object.fromEntries(edits("trip").map(c => [c.field_id, c.value]));
  assert.equal(summary.end_date, "2027-11-07");
  assert.equal(summary.status, undefined);
  assert.deepEqual(summary.style, tables.drafts[0].values.style);
});

Deno.test("A02 • import only selected reservations and never import payments or omitted fields", async () => {
  for (const mode of ["on", "off"]) {
    const { adopt, tables, calls, inserts, edits } = fixture(mode);
    await adopt();
    const orders = inserts("bookings");
    assert.equal(orders.length, 1);
    assert.equal(orders[0].values.status, "to-book");
    assert.equal(orders[0].values.date, "2027-11-06");
    assert.equal(orders[0].values.end_date, "2027-11-10");
    assert(!("paid" in orders[0].values));
    if (mode === "off") for (const id of ["currency", "quote", "billing"]) assert(!(id in orders[0].values));
    else assert.equal(orders[0].values.quote, 1440);
    assert.deepEqual(inserts("coverage")[0].values.booking, ref("bookings", orders[0].record_id));
    assert.equal(inserts("todos").length, 2);
    assert.deepEqual(inserts("todos")[0].values.booking, ref("bookings", orders[0].record_id));
    for (const c of edits("trip")) tables.trip[0].values[c.field_id] = c.value;
    await adopt();
    assert.equal(calls.length, 1);
  }
});

Deno.test("A04 • reused IDs retain issued tickets and check-ins, unmatched references remain in an archive", async () => {
  const { tables, adopt, inserts, op, edits, host } = fixture();
  tables.stops.push(row("room", { title: "旅馆", date: "D0", from_draft: "hotel" }), row("lost", { title: "旅馆", date: "D3", note: "📖".repeat(32000) }));
  tables.bookings.push(row("issued", { title: "已付款", status: "booked", paid: 1340, date: "2027-11-03" }));
  tables.coverage.push(row("link", { booking: ref("bookings", "issued"), item: ref("stops", "room") }));
  tables.current.push(row("now", { item: ref("stops", "lost") }));
  tables.footprints.push(row("seen", { item: ref("stops", "lost") }));
  await adopt();
  assert.deepEqual(op("bookings"), []);
  assert.deepEqual(op("footprints"), []);
  assert.deepEqual(op("coverage"), []);
  assert.equal(edits("current")[0].value, null);
  assert(inserts("todos").some(r => r.record_id === "review-issued"));
  assert.deepEqual(op("stops").find(o => o.op === "table.delete_records")!.records!.map(r => r.record_id), ["lost"]);
  assert.match(host.notices[0], /未匹配/);
  assert.match(host.notices[0], /手册/);
  const parts = inserts("plan_history").map(r => String(r.values.snapshot));
  assert(parts.length > 1 && parts.every(s => s.length <= 65536));
  assert.equal(JSON.parse(parts.join("")).stops[1].values.note, tables.stops[1].values.note);
});

Deno.test("A05 • cancel, stale estimate, malformed branch and a concurrent commit never open the new plan", async () => {
  const { host, tables, adopt, calls, scope, estimate, api } = fixture();
  host.confirmed = false;
  await adopt();
  assert.equal(calls.length, 0);
  host.confirmed = true;
  const old = estimate();
  tables.quotes[1].rev++;
  await assert.rejects(api.adoptDraft(tables.drafts[0], scope, old, "2027-11-06", "Asia/Tokyo"), /核对/);
  assert.equal(calls.length, 0);
  tables.draft_plan[2].values.parent = ref("draft_plan", "second");
  await assert.rejects(adopt(), /父项/);
  assert.equal(calls.length, 0);
  tables.draft_plan[2].values.parent = ref("draft_plan", "museum");
  host.outcome = "conflict";
  await assert.rejects(adopt(), /conflict/);
  assert.equal(calls.length, 1);
  for (const id of ["trip", "drafts", "draft_choices", "draft_plan", "choices", "stops", "bookings", "coverage", "quotes", "budgets", "todos"]) {
    assert(calls[0].guards.some(g => g.target.entity_id === id && g.expect.rev === 23));
  }
  assert.deepEqual(host.events, []);
});

Deno.test("A06 • the first adoption changes only the original preparation home, in the guarded adoption commit", async () => {
  for (const mode of ["first", "old", "custom", "member", "again"]) {
    const { host, tables, adopt, calls } = fixture();
    host.context.config.start_on_adoption = mode !== "old";
    host.context.manage = mode !== "member";
    if (mode === "custom") host.home = "album";
    if (mode === "again") tables.trip[0].values.adoption = { draft: "a2" };
    await adopt(false);
    assert.equal(calls.length, 1);
    const changes = calls[0].operations.filter(o => o.op === "entity.set_props");
    assert.deepEqual(changes, mode === "first" ? [{
      op: "entity.set_props", entity_id: "root", key: "config", props: { default_surface: "overview" }, expect: { default_surface: 17 },
    }] : []);
    assert.equal(host.notices[0].includes("首页"), mode === "first");
  }
});
