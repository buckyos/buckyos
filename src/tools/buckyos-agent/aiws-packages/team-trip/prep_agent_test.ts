import assert from "node:assert/strict";
import { creation, prepPrompts } from "./src/creation.ts";

const source = ["labels", "pages", "planning", "organize", "panel", "adoption", "prep-agent"]
  .map(name => Deno.readTextFileSync(new URL("./src/" + name + ".js", import.meta.url))).join("\n");
const load = new Function("aiws", "document", "prepPrompts", source + "\nreturn { prepJobResult, prepTaskText, requestPrep, deliverPrep }");
const row = (record_id: string, values: Record<string, unknown>, rev = 1) => ({
  record_id, values, rev, revs: Object.fromEntries(Object.keys(values).map(key => [key, rev])),
});
type Row = ReturnType<typeof row>;
type Op = { source_id: string; op: string; records: Row[]; values: { field_id: string; value: unknown }[] };
const setup = (options = {}) => load({
  locale: "en", context: { config: {}, principal: "alice", interactive: true, agent: true },
  bindings: { prep_jobs: { entity_id: "prep_jobs", capabilities: ["update"] } }, notify() {}, ...options,
}, { getElementById() {} }, prepPrompts);
const job = (kind: string, snapshot = {}, target = "", state = "done") =>
  row("task", { kind, snapshot: JSON.stringify(snapshot), target, state });
const { prepJobResult } = setup();

Deno.test("places remain accessible when the itinerary fails, and a different branch cannot complete the job", () => {
  const tables: Record<string, Row[]> = { places: [row("lake", { request: "task", lat: 0, lon: -89.4 })],
    outlines: [row("a", { request: "task", places: ["lake"] }), row("other", { places: ["lake"] })],
    drafts: [row("draft", { request: "task", outline: "other" })],
    draft_plan: [row("visit", { title: "Walk", draft: "draft", date: "D0" })] };
  const get = (name: string) => tables[name];
  assert.equal(prepJobResult(job("places"), get).state, "done");
  const partial = prepJobResult(job("full"), get);
  assert.equal(partial.state, "partial");
  assert.equal(partial.outline.record_id, "a");
  tables.drafts[0].values.outline = "a";
  assert.equal(prepJobResult(job("full", {}, "", "running"), get).state, "running");
  assert.equal(prepJobResult(job("full"), get).state, "done");
  tables.places = [];
  assert.equal(prepJobResult(job("places"), get).state, "partial");
  assert.equal(prepJobResult(job("full"), () => []).state, "unverified");
});

Deno.test("location coverage checks every proposed or reused point and recovers after repair", () => {
  const tables: Record<string, Row[]> = {
    places: [row("lake", { lat: 0, lon: -89 }), row("cafe", { request: "task" }), row("other", {})],
    outlines: [row("a", { request: "task", places: ["lake"] })],
    drafts: [row("x", { request: "task", outline: "a" })],
    draft_plan: [row("visit", { draft: "x", title: "Lake", date: "D1" })],
  };
  const get = (name: string) => tables[name];
  const snapshot = { places: [{ id: "cafe" }] };
  const result = (kind: string) => prepJobResult(job(kind, snapshot), get);
  assert.equal(prepJobResult(job("locate", snapshot, "", "sent"), get).state, "sent");
  for (const point of [{}, { lat: 20 }, { lon: -80 }, { lat: "20", lon: 10 }, { lat: -91, lon: 10 }, { lat: 20, lon: 181 }]) {
    tables.places[1] = row("cafe", { request: "task", ...point });
    for (const kind of ["places", "full", "locate"]) {
      assert.equal(result(kind).state, "partial");
      assert.equal(result(kind).missing, 1);
    }
  }
  tables.places[1] = row("cafe", { request: "task", lat: 20, lon: -89 });
  for (const kind of ["places", "full", "locate"]) assert.equal(result(kind).state, "done");
  tables.places[0] = row("lake", {});
  assert.equal(result("places").state, "partial");
  assert.equal(result("locate").state, "done");
});

Deno.test("a draft uses the original selection and lodging instructions even after edits", () => {
  const snapshot = { places: ["lake"], lodging: "One hotel", notes: "No shopping" };
  const result = row("draft", { request: "task", outline: "a", snapshot });
  const tables: Record<string, Row[]> = { places: [row("lake", {})], outlines: [row("a", { ...snapshot, lodging: "Two hotels" })],
    drafts: [result], draft_plan: [row("visit", { title: "Walk", draft: "draft", date: "D0" })] };
  const check = () => prepJobResult(job("draft", snapshot, "a"), (name: string) => tables[name]);
  assert.equal(check().state, "done");
  assert.equal(check().stale, true);
  result.values.snapshot = tables.outlines[0].values;
  assert.equal(check().state, "partial");
});

Deno.test("only a complete estimate for the requested version with valid unpaid lines can finish", () => {
  const snapshot = { version: "v1", notes: "USD", plan: [row("visit", {})], choices: [] };
  const budget = row("task", { request: "task", draft: "a1", version: "v1", notes: "USD", complete: false });
  const quote = row("ticket", { budget: "task", items: ["visit"], status: "to-book" });
  const tables: Record<string, Row[]> = { budgets: [budget], quotes: [quote], drafts: [row("a1", {})] };
  const check = () => prepJobResult(job("budget", snapshot, "a1"), (name: string) => tables[name]).state;
  assert.equal(check(), "partial");
  budget.values.complete = true;
  assert.equal(check(), "done");
  budget.values.version = "v2";
  assert.equal(check(), "partial");
  budget.values.version = "v1";
  quote.values.items = ["wrong"];
  assert.equal(check(), "partial");
  quote.values.items = ["visit"];
  quote.values.paid = 10;
  assert.equal(check(), "partial");
});

Deno.test("material results match purpose, directory and request, and travel checks match their own job", () => {
  const file = { dir: "materials", name: "task-park.png", image: true };
  const check = (purpose: string) => prepJobResult(job("materials", { purpose }), () => [], [file]).state;
  assert.equal(check("stamp"), "unverified");
  assert.equal(check("cover"), "done");
  file.image = false;
  assert.equal(check("guide"), "done");
  assert.equal(check("cover"), "unverified");
  file.name = "different.pdf";
  assert.equal(check("guide"), "unverified");
  assert.equal(prepJobResult(job("checks"), () => [row("a", { request: "task" })]).state, "done");
  assert.equal(prepJobResult(job("checks"), () => [row("a", { request: "other" })]).state, "unverified");
});

Deno.test("both languages describe the same destinations and keep oversized snapshots in the task table", () => {
  assert.deepEqual(creation.prompt, prepPrompts.full);
  for (const locale of ["zh", "en"] as const) {
    const { prepTaskText } = setup({ locale });
    for (const [kind, prompt] of Object.entries(prepPrompts)) {
      const text = prepTaskText("task", job(kind, { notes: "x".repeat(6000) }, "focus").values);
      for (const expected of ["prep_jobs/task", "target: focus", "snapshot", "bookings", prompt[locale]]) assert(text.includes(expected));
      if (["places", "full", "draft", "locate"].includes(kind)) {
        for (const expected of ["WGS84", "lat", "lon", "OpenStreetMap", "partial"]) assert(prompt[locale].includes(expected));
      }
      assert(!text.includes("xxx"));
    }
  }
});

Deno.test("an unavailable Agent preserves a retryable request and retry checks revisions and authorship", async () => {
  let current = row("pending", {});
  const host = {
    read: () => ({ content: current }), input: () => ({ records: () => [] }),
    submit: ([op]: Op[]) => {
      assert.equal(op.source_id, "prep_jobs");
      if (op.op === "table.insert_records") current = row(op.records[0].record_id, op.records[0].values);
      else current = row(current.record_id, { ...current.values, ...Object.fromEntries(op.values.map(v => [v.field_id, v.value])) }, current.rev + 1);
      return { status: "accepted" };
    },
  };
  await assert.rejects(setup(host).requestPrep("places", { trip: { month: "Fall" } }), /Agent/);
  assert.equal(current.values.state, "failed");
  const first = current;
  const { deliverPrep } = setup({ ...host, sendToAgent(text: string, id: string) {
    assert.equal(id, first.record_id);
    assert(text.includes("Fall"));
    return true;
  } });
  await assert.rejects(deliverPrep(first.record_id, { ...first.values, author: "bob" }, first));
  await assert.rejects(deliverPrep(first.record_id, first.values, { ...first, rev: 0 }));
  assert.equal(await deliverPrep(first.record_id, first.values, first), first.record_id);
  assert.equal(current.values.state, "sent");
  await assert.rejects(deliverPrep(first.record_id, first.values, first));
});
