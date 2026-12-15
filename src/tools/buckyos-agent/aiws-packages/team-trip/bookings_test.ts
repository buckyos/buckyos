import assert from "node:assert/strict";

const source = ["labels", "planning", "bookings", "pages", "organize", "panel"]
  .map(name => Deno.readTextFileSync(new URL("./src/" + name + ".js", import.meta.url))).join("\n");

async function review(accounting?: "on" | "off") {
  const row = (record_id: string, values: object) => ({ record_id, values });
  const tables = new Map([
    ["trip", [row("summary", accounting ? { accounting, currency: "JPY" } : {})]],
    ["stops", []], ["roster", []], ["coverage", []],
    ["bookings", [row("hotel", { paid: 300, quote: 400 }), row("train", { paid: 50, currency: "eur" })]],
    ["expenses", [row("hotel-bill", { currency: "JPY", paid: 300, budget: 500,
      booking: { entity_id: "bookings", selector: { kind: "table_record", record_id: "hotel" } } })]],
  ]);
  const watched = new Set<string>(), reads = new Set<string>();
  const host = {
    locale: "zh", context: { config: { mode: "orders", accounting } },
    bindings: Object.fromEntries([...tables.keys()].map(entity_id => [entity_id, { entity_id }])),
    input: (name: string) => ({ records: () => { reads.add(name); return tables.get(name); } }),
    groups: () => Promise.resolve({ complete: true, groups: [] }),
    watch: (name: string) => watched.add(name), ready: () => {},
  };
  const lines: string[] = [];
  const app = {
    dataset: {}, replaceChildren: () => { lines.length = 0; },
    append: (...nodes: { textContent: string }[]) => lines.push(...nodes.map(n => n.textContent)),
  };
  const document = { body: {}, getElementById: () => app, createElement: () => ({ dataset: {} }) };
  await new Function("aiws", "document", source + "\nreturn mount()")(host, document);
  return { lines, watched, reads };
}

Deno.test("booking review without accounting skips expenses and costs but keeps coverage", async () => {
  const { lines, watched, reads } = await review("off");
  assert.ok(watched.has("coverage") && reads.has("bookings"));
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
