import assert from "node:assert/strict";
import { upgradeDefinitions } from "./make.ts";

const source = ["labels", "planning", "bookings", "pages", "organize", "panel"]
  .map(name => Deno.readTextFileSync(new URL("./src/" + name + ".js", import.meta.url))).join("\n");

async function review(accounting?: "on" | "off", mode = "orders") {
  const row = (record_id: string, values: object) => ({ record_id, values });
  const tables = new Map([
    ["trip", [row("summary", accounting ? { accounting, currency: "JPY" } : {})]],
    ["stops", []], ["choices", []], ["roster", []], ["coverage", []], ["footprints", []],
    ["todos", [row("memory", { title: "旅行回忆" })]],
    ["bookings", [row("hotel", { paid: 300, quote: 400 }), row("train", { paid: 50, currency: "eur" })]],
    ["expenses", [row("hotel-bill", { currency: "JPY", paid: 300, budget: 500,
      booking: { entity_id: "bookings", selector: { kind: "table_record", record_id: "hotel" } } })]],
  ]);
  const watched = new Set<string>(), reads = new Set<string>();
  const host = {
    locale: "zh", context: { config: { mode, task: "memory", accounting: mode === "orders" ? accounting : undefined } },
    read: (id: string) => { reads.add(id); return { content: { payload: {} } }; },
    bindings: Object.fromEntries([...tables.keys()].map(entity_id => [entity_id, { entity_id, capabilities: ["read"] }])),
    input: (name: string) => ({ records: () => { reads.add(name); return tables.get(name); } }),
    groups: () => Promise.resolve({ complete: true, groups: [] }),
    watch: (name: string) => watched.add(name), ready: () => {},
  };
  const lines: string[] = [];
  const app = {
    dataset: {}, querySelectorAll: () => [], replaceChildren: () => { lines.length = 0; },
    append: (...nodes: { textContent: string }[]) => lines.push(...nodes.map(n => n.textContent)),
  };
  const document = { body: {}, getElementById: () => app, createElement: () => ({ dataset: {} }) };
  await new Function("aiws", "document", source + "\nreturn mount()")(host, document);
  return { lines, watched, reads };
}

Deno.test("both booking reviews and the memory page skip expense reads and watches when accounting is off", async () => {
  const definitions = upgradeDefinitions();
  for (const id of ["prep-orders", "coverage"]) {
    const panel = definitions.find(op => op.entity_id === id)!.payload as { config: { mode: string; accounting: string } };
    assert.equal(panel.config.mode, "orders");
    assert.equal(panel.config.accounting, "{{data:/accounting}}");
  }
  for (const mode of ["finish", "publish"]) {
    const { lines, watched, reads } = await review("off", mode);
    assert.ok(lines.includes("旅行回忆"));
    assert.ok(watched.has("todos") && reads.has("todos"));
    assert.equal(reads.has("root"), mode === "publish");
    assert.ok(!watched.has("expenses") && !reads.has("expenses"));
  }
  const { lines, watched, reads } = await review("off");
  assert.ok(watched.has("coverage") && reads.has("bookings") && watched.has("choices"));
  assert.ok(!watched.has("expenses") && !reads.has("expenses"));
  assert.ok(lines.includes("预订核对"));
  assert.doesNotMatch(lines.join("\n"), /报价|预算|实付|货币/);
});

Deno.test("default currency combines linked payments once and leaves other currencies separate", async () => {
  const { lines } = await review("on");
  assert.ok(lines.includes("默认记账货币 · JPY"));
  assert.ok(lines.includes("JPY · 报价 400 · 预算 500 · 实付 300"));
  assert.ok(lines.includes("EUR · 报价 — · 预算 0 · 实付 50"));
});

Deno.test("existing trips without accounting settings keep the unlabelled totals", async () => {
  const { lines } = await review();
  assert.ok(lines.includes("— · 报价 400 · 预算 0 · 实付 300"));
  assert.ok(lines.includes("JPY · 报价 — · 预算 500 · 实付 300"));
});

const row = (record_id: string, values: Record<string, unknown>) => ({ record_id, values, revs: {} });
const ref = (entity_id: string, record_id: string) => ({ entity_id, version: { mode: "live_head" }, selector: { kind: "table_record", record_id } });
const bindings = Object.fromEntries(["bookings", "coverage", "todos", "roster", "stops", "choices"].map(entity_id => [entity_id, { entity_id, capabilities: ["read"] }]));
const { totals, reviewTask, bookingNeeds } = new Function("aiws", "document", source + "\nreturn { totals, reviewTask, bookingNeeds }")(
  { locale: "zh", context: { config: {} }, bindings }, { getElementById: () => ({}) },
);

Deno.test("billing roles govern payments independently of tree depth and duplicate links", () => {
  const booking = (id: string) => ref("bookings", id);
  const legs = [
    row("outbound", { paid: 4160, billing: "included", parent: booking("flight") }),
    row("return", { paid: 4320, billing: "included", parent: booking("flight") }),
  ];
  const bill = row("expense", { paid: 8480, budget: 9000, booking: booking("flight") });
  const flight = row("flight", { paid: 8480, quote: 8600 });
  const first = totals([flight, ...legs], [bill, row("again", { paid: 4320, booking: booking("return") })], bindings, "CNY");
  assert.deepEqual(first.get("CNY"), { paid: 8480, quote: 8600, budget: 9000, quoted: 1 });
  flight.values.billing = "summary";
  for (const leg of legs) leg.values.billing = "independent";
  const second = totals([flight, ...legs, row("taxi", { paid: 60000, currency: "JPY" })], [bill], bindings, "CNY");
  assert.equal(second.get("CNY").paid, 8480);
  assert.equal(second.get("JPY").paid, 60000);
  delete legs[0].values.parent;
  legs[1].values.billing = "included";
  const third = totals([flight, ...legs], [], bindings, "CNY");
  assert.equal(third.get("CNY").paid, 4160);
  const zero = totals([row("free", { paid: 0, quote: 0 })], [row("bill", { booking: booking("free"), paid: 20 })], bindings, "CNY");
  assert.deepEqual(zero.get("CNY"), { paid: 0, quote: 0, budget: 0, quoted: 1 });
});

Deno.test("D0 preserves manual edits, fills the link once and reopens a completed review without losing its parent", () => {
  const order = row("flight", { title: "机票", assignee: ["bob"] });
  const booking = ref("bookings", "flight");
  const created = reviewTask(order, undefined, true).records[0];
  assert.equal(created.record_id, "review-flight");
  assert.deepEqual(created.values.booking, booking);
  assert.equal(created.values.category, "booking");
  const manual = row(created.record_id, { status: "doing", due: "D-1", parent: ref("todos", "tickets"), title: "出票", assignee: ["alice"] });
  assert.deepEqual(reviewTask(order, manual, true).values.map((v: {field_id: string}) => v.field_id), ["booking", "category"]);
  Object.assign(manual.values, { booking, category: "booking" });
  assert.equal(reviewTask(order, manual, true), null);
  for (const status of ["done", "skipped"]) {
    manual.values.status = status;
    assert.deepEqual(reviewTask(order, manual, true).values.map((v: {field_id: string; value: unknown}) => [v.field_id, v.value]),
      [["status", "todo"], ["done_at", null]]);
  }
  manual.values.booking = ref("bookings", "other");
  assert.throws(() => reviewTask(order, manual, true));
  assert(!("booking" in reviewTask(order, undefined, false).records[0].values));
});

Deno.test("coverage counts linked travellers across orders, not parents or assignees", () => {
  const roster = ["a", "b", "c", "d", "e", "f"].map(title => row(title, { title }));
  const stops = [row("flight", { date: "D0", needs_booking: true })];
  const orders = [
    row("all", { status: "booked", members: ["a", "b", "c", "d", "e", "f"] }),
    row("first", { parent: ref("bookings", "all"), status: "partial", date: "2027-04-12", members: ["a", "b", "c", "d"] }),
    row("second", { status: "booked", members: ["e"], member_names: "f" }),
  ];
  const link = (id: string) => row(id, { booking: ref("bookings", id), item: ref("stops", "flight") });
  const coverage: ReturnType<typeof row>[] = [];
  const tables = new Map([["roster", roster], ["stops", stops], ["choices", []], ["bookings", orders], ["coverage", coverage]]);
  const need = (start = "2027-04-12") => bookingNeeds(bindings, (id: string) => tables.get(id), start)[0];
  assert.equal(need().status, "missing");
  coverage.push(link("first"));
  assert.deepEqual(need().missing, ["e", "f"]);
  orders[1].values.assignee = ["e", "f"];
  assert.deepEqual(need().missing, ["e", "f"]);
  assert.equal(need("2027-04-13").status, "review");
  coverage[0].values.nights = 2;
  assert.equal(need("2027-04-13").status, "partial");
  coverage.push(link("second"));
  assert.equal(need().status, "booked");
  Object.assign(stops[0].values, { audience: "members", group_ids: ["private"] });
  assert.equal(need().verify, true);
  assert.equal(need().status, "partial");
  orders[1].values.status = orders[2].values.status = "cancelled";
  assert.equal(need().status, "cancelled");
});

Deno.test("the booking review follows the selected alternative and ignores abandoned choices", () => {
  const choice = ref("choices", "dinner");
  const stops = ["a", "b"].map(id => row(id, { date: "D1", needs_booking: true, choice }));
  const dinner = row("dinner", {});
  const tables = new Map([["stops", stops], ["choices", [dinner]]]);
  const active = () => bookingNeeds(bindings, (id: string) => tables.get(id) ?? []).map(({ stop }: { stop: typeof dinner }) => stop.record_id);
  assert.deepEqual(active(), []);
  dinner.values.selected = ref("stops", "b");
  assert.deepEqual(active(), ["b"]);
  dinner.values.selected = ref("stops", "a");
  assert.deepEqual(active(), ["a"]);
});
