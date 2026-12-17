import assert from "node:assert/strict";
import { prepLayout, upgradeDefinitions } from "./make.ts";

const source = Deno.readTextFileSync(new URL("./src/preparation.js", import.meta.url));
const { coordinates, draftMove, prepBranches } = new Function(`
  const cfg = {mode:'test'}, t = key => key, localId = value => value,
    change = (name, row, update) => ({ id: row.record_id, ...update })
  ${source}
  return { coordinates, draftMove, prepBranches }
`)();

Deno.test("A new preparation canvas reveals planning and execution separately and keeps its own sources", () => {
  const ops = upgradeDefinitions();
  const create = (id: string) => ops.find(o => o.op === "entity.create" && o.entity_id === id)!;
  const rules = prepLayout.visible_when_populated;
  const hidden = new Set(rules.flatMap(rule => rule.blocks.map(b => b.entity_id)));
  assert.deepEqual(ops.filter(o => o.parent_id === "page-prep" && !hidden.has(String(o.entity_id))).map(o => o.entity_id), ["organizer"]);
  assert.deepEqual(rules[1].sources, [{ entity_id: "plan" }]);
  assert.equal(create("materials-1").parent_id, "page-prep");
  const draft = create("draft_plan").payload as { fields: {field_id: string; ref_table?: string}[] };
  assert.equal(draft.fields.find(f => f.field_id === "parent")?.ref_table, "draft_plan");
  assert.equal(draft.fields.find(f => f.field_id === "choice")?.ref_table, "draft_choices");
  assert(!draft.fields.some(f => f.ref_table === "plan" || f.ref_table === "choices"));
});

Deno.test("Candidate coordinates preserve zero, accept Chinese punctuation and reject links and out-of-range pins", () => {
  assert.deepEqual(coordinates(" 0，-99.172532 "), { lat: 0, lon: -99.172532 });
  assert.deepEqual(coordinates("-90 180"), { lat: -90, lon: 180 });
  for (const value of ["", "unknown", "35.2", "91,40", "3,181", "0,0,0", "https://maps.app.goo.gl/abc"]) {
    assert.equal(coordinates(value), undefined);
  }
});

Deno.test("Two versions of A and one of B have separate columns under their source outlines", () => {
  const outlines = ["A", "B"].map(record_id => ({ record_id }));
  const drafts = ["A1", "B1", "A2"].map(record_id => ({ record_id, values: { outline: record_id[0] } }));
  const views = prepBranches(outlines, drafts, 3500);
  assert.deepEqual(views.map((v: {type: string; row: {record_id: string}; placement: {x: number}}) =>
    [v.type, v.row.record_id, v.placement.x]), [["outline", "A", 0], ["table", "A1", 0], ["draft", "A1", 0],
    ["table", "A2", 914], ["draft", "A2", 914], ["outline", "B", 1828], ["table", "B1", 1828], ["draft", "B1", 1828]]);
  assert(views[0].placement.y === 3500 && views[2].placement.y > views[1].placement.y);
});

Deno.test("Swapping days, moving a whole subtree and reordering leave fixed times and parents alone", () => {
  const rows = [
    { record_id: "visit", values: { date: "D0", time: "09:10" } },
    { record_id: "ticket", values: { date: "D0", parent: "visit" } },
    { record_id: "queue", values: { date: "D0", parent: "ticket" } },
    { record_id: "lunch", values: { date: "D1", period: "lunch" } },
    { record_id: "return", values: { date: "D1" } },
  ];
  assert.deepEqual(draftMove(rows, { day: "D0", to: "D1" }), rows.map(({ record_id: id, values }) =>
    ({ id, date: values.date === "D0" ? "D1" : "D0" })));
  assert.deepEqual(draftMove(rows, { id: "visit", to: "D1", before: "return" }), [
    { id: "visit", date: "D1", sort_key: "m00001h" }, { id: "ticket", date: "D1" }, { id: "queue", date: "D1" },
    { id: "lunch", date: "D1", sort_key: "m00000h" }, { id: "return", date: "D1", sort_key: "m00002h" },
  ]);
  assert.deepEqual(draftMove(rows, { id: "return", to: "D1", before: "lunch" }), [
    { id: "lunch", date: "D1", sort_key: "m00001h" }, { id: "return", date: "D1", sort_key: "m00000h" },
  ]);
  assert.throws(() => draftMove(rows.slice(1), { day: "D0", to: "D1" }), /conflict/);
});
