import assert from "node:assert/strict";

const src = (file: string) => Deno.readTextFileSync(new URL("./src/" + file + ".js", import.meta.url));
const model = new Function("aiws", "document", [
  ...["labels", "pages", "planning", "organize", "panel", "materials"].map(src),
  "return { handbookBody, handbookRevision, openDay, pageSpec, localRef, selectPlaceFile, publicPlaceNotes, resourceFiles, materialFiles, artColor, uploadAttachment }",
].join("\n"));
const inputs = { trip: "trip", stops: "plan", choices: "choices", places: "places", media: "place_media", materials: "materials-d",
  roster: "roster", footprints: "footprints", photos: "photos-d", stamps: "stamps-d" };
const host = {
  locale: "zh",
  context: { config: { toolbar: { zones: { quick: { selection: {} } } } }, create: true },
  bindings: Object.fromEntries(Object.entries(inputs).map(([k, entity_id]) => [k, { entity_id }])),
};
const stub = { getElementById: () => null };
const { localRef, handbookBody, handbookRevision, selectPlaceFile, artColor } = model(host, stub);
const row = (record_id: string, values: object) => ({ record_id, rev: 1, revs: {}, values });
const trip = { start_date: "2027-11-06", handbook: { reminder: "请带外套", checklist: "手机与门票" } };
const places = [row("a", { title: "面馆", address: "南街" }), row("b", { title: "面馆", address: "北街" })];
const stops = [
  row("station", { date: "D0", title: "车站集合", time: "16:00" }),
  row("wake", { date: "D1", kind: "wake", title: "起床", time: "07:30" }),
  row("meet", { date: "D1", kind: "meeting", title: "集合", time: "08:40", location_text: "酒店前台" }),
  row("food", { date: "2027-11-07", title: "午餐", period: "noon", place: localRef("places", "b"), choice: localRef("choices", "lunch") }),
  row("other", { date: "D1", title: "替代餐厅", place: localRef("places", "a"), choice: localRef("choices", "lunch") }),
];
const choices = [row("lunch", { selected: localRef("stops", "food") })];

Deno.test("a handbook starts with known reminders and uses chosen stops, actual dates and the selected place ID", () => {
  const result = handbookBody("D1", trip, stops, choices, places);
  assert.equal(result.snapshot.date, "2027-11-07");
  assert.match(result.blocks[0].text, /07:30.*起床.*08:40.*酒店前台.*请带外套/s);
  assert.equal(result.blocks[1].id, "overview");
  assert.match(result.blocks.at(-2).text, /中午.*午餐.*北街/s);
  assert.doesNotMatch(JSON.stringify(result.blocks), /南街|替代餐厅|车站|12:00|checkbox/i);
  assert.deepEqual(result.locations, ["b"]);
  assert.deepEqual([...result.records], ["wake", "meet", "food"]);
  assert.equal(result.snapshot.version, handbookRevision(stops.slice(1), "D1", "2027-11-07"));
  assert.notEqual(result.snapshot.version, handbookRevision(stops.slice(2), "D1", "2027-11-07"));
  const alternative = handbookBody("D1", { handbook: { order: "timeline", checklist: "" } }, stops, choices, places);
  assert.equal(alternative.blocks.at(-1).id, "overview");
  assert.deepEqual(alternative.locations, []);
});

Deno.test("creating a flow page once never overwrites the team's edited note", async () => {
  const created = new Map();
  const values = { stops, choices, places, trip: [row("summary", trip)] };
  const { openDay } = model({
    ...host, input: (id: keyof typeof values) => ({ records: () => values[id] }),
    openPage: (id: string) => created.has(id), outline: () => [], confirm: () => true,
    page: (spec: { seed: string }) => created.set(spec.seed, spec),
  }, stub);
  await openDay(1);
  const page = created.get("trip-day-1");
  assert.equal(page.layout, "flow");
  assert.equal(page.blocks[1].payload.view.type, "richtext");
  assert.equal(page.blocks.find((b: { id: string }) => b.id === "plan").payload.source_ref.entity_id, "plan");
  page.blocks[1].text = "明早不集合";
  await openDay(1);
  assert.equal(created.get("trip-day-1").blocks[1].text, "明早不集合");
  assert.equal(created.size, 1);
});

Deno.test("only readable shared place annotations for the requested record are included", async () => {
  const { publicPlaceNotes } = model({
    ...host,
    outline: () => ["a", "b", "private", "gone"].map(entity_id => ({ entity_id, type_id: "buckyos.annotation", target_id: "places" })),
    read: (id: string) => {
      if (id === "gone") return Promise.reject(new Error("gone"));
      return Promise.resolve({ scope: id === "private" ? "personal" : "shared",
        content: { payload: { target: localRef("places", id === "a" ? "a" : "b"), body: "北门\n有电梯", kind: "note" } } });
    },
  }, stub);
  assert.deepEqual(await publicPlaceNotes(new Set(["b"])), [{ id: "b", place: "b", title: "北门" }]);
});

Deno.test("material references reuse original files, separate stamp/cover and never write to the photo wall", async () => {
  const file = { name: "北门.jpg", dir: "materials", parent: "page-prep-content", object_id: "file-1" };
  const [asset, cover] = selectPlaceFile(places[1], file, "cover", [
    row("old", { place: localRef("places", "b"), priority: 7, role: "cover" }),
    row("other", { place: localRef("places", "a"), priority: 9, role: "cover" }),
  ]);
  assert.equal(asset.payload.object_id, file.object_id);
  assert.equal(cover.source_id, "place_media");
  assert.equal(cover.records[0].values.priority, 8);
  assert.equal(cover.records[0].values.place.selector.record_id, "b");
  const [, candidate] = selectPlaceFile(places[1], file, "gallery", []);
  assert.equal(candidate.records[0].values.role, "gallery");
  const [stamp, update] = selectPlaceFile(places[1], file, "stamp");
  assert.equal(stamp.entity_id, "stamps-d");
  assert.equal(update.values[0].field_id, "default_stamp");
  const [doc, attach] = selectPlaceFile(places[1], { ...file, name: "菜单.pdf" }, "guide");
  assert.equal(attach.values[0].field_id, "resources");
  assert.deepEqual(attach.values[0].value, [{ entity_id: doc.entity_id }]);
  const { resourceFiles } = model({ ...host, read: () => Promise.resolve({ content: doc }) }, stub);
  const renamed = { ...file, name: "renamed.pdf" };
  assert.deepEqual(await resourceFiles({ resources: attach.values[0].value }, [renamed]), [renamed]);
  assert.equal(artColor("#abcd14"), "#abcd14");
  assert.equal(artColor("url(invalid)"), "");
});

Deno.test("a private or unreadable directory cannot supply candidates", async () => {
  const members = { cover: { kind: "file", object_id: "obj", media_type: "image/png" } };
  const files = (scope: string, hidden: boolean, capabilities: string[]) => model({
    ...host, bindings: { materials: { entity_id: "materials-d", capabilities } },
    read: () => Promise.resolve({ scope, content: { payload: { members, meta: { private: hidden } } } }),
  }, stub).materialFiles();
  assert.deepEqual(await files("personal", false, ["read"]), []);
  assert.deepEqual(await files("shared", true, ["read"]), []);
  assert.deepEqual(await files("shared", false, []), []);
  assert.equal((await files("shared", false, ["read"]))[0].object_id, "obj");
});

Deno.test("a place attachment preserves older links, checks access before upload and never replaces a namesake", async () => {
  const dir = { type_id: "buckyos.dir", scope: "shared", capabilities: ["read", "append"],
    content: { payload: { members: { "路线.txt": { kind: "file", object_id: "old" } } } } };
  const table = { parent_id: "folder", capabilities: ["read", "update"] };
  const folder = { capabilities: ["structure"] };
  const docs = new Map<string, unknown>([["materials-d", dir], ["places", table], ["folder", folder]]);
  const place = { ...row("p", { resources: [{ entity_id: "ref" }] }), revs: { resources: 9 } };
  const file = new File(["新的路线"], "路线.txt");
  const writes: Record<string, unknown>[][] = [];
  let uploads = 0;
  const { uploadAttachment } = model({
    ...host, context: { ...host.context, interactive: true },
    bindings: { ...host.bindings, places: { entity_id: "places", capabilities: table.capabilities } },
    read: (id: string) => Promise.resolve(docs.get(id)),
    upload: () => { uploads++; return { object_id: "new" }; },
    submit: (ops: Record<string, unknown>[]) => { writes.push(ops); return { status: "accepted" }; },
  }, stub);
  dir.scope = "personal";
  await assert.rejects(uploadAttachment(file, stops[0], place));
  dir.scope = "shared";
  folder.capabilities = [];
  await assert.rejects(uploadAttachment(file, stops[0], place));
  assert.equal(uploads, 0);
  folder.capabilities = ["structure"];
  await uploadAttachment(file, stops[0], place);
  assert.equal(writes.length, 1);
  const [add, asset, link] = writes[0];
  assert.equal(add.entity_id, "materials-d");
  assert.notEqual(add.name, file.name);
  assert.deepEqual(add.expect, { rev: 0 });
  assert.deepEqual(link.values, [{ record_id: "p", field_id: "resources", expect: { rev: 9 },
    value: [{ entity_id: "ref" }, { entity_id: asset.entity_id }] }]);
});
