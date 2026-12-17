import assert from "node:assert/strict";
import { bookingRows, checkinBlock, connect, installedCheckin, mapRows, phonePhotoUpdate, phoneUpdates, placeDetailUpdate, planNotes, shareUpdate, upgrade, upgradeFilter } from "./upgrade.ts";
import { bookingConfig, checkin, notesDefaults, notesWall, phoneBar, phoneMap, photoDefaults, placeDetail, shareTargets, upgradeDefinitions, visitBindings, visit_fields } from "./make.ts";
import { placeCheckin } from "../../../../frame/aiworkspace/controls/tabledefs.ts";
import { filter } from "./src/overview.ts";

const row = (record_id: string, values: Record<string, unknown>) => ({ record_id, values, revs: {} });

Deno.test("Postcards keep a single set of bindings across entrance points and preserve author overrides", () => {
  const blocks = new Map(upgradeDefinitions().filter(op => op.op === "entity.create").map(op => [op.entity_id, op.payload]));
  for (const id of ["footprints-passport", "footprints-timeline"]) {
    const original = blocks.get(id) as { bindings: object; config: { visit_fields: object } };
    assert.deepEqual(original.bindings, visitBindings);
    assert.deepEqual(original.config.visit_fields, visit_fields);
    assert.deepEqual(checkinBlock(original), { config: original.config, bindings: original.bindings });
    const old = { ...original, bindings: { stamps: { entity_id: "mine" } }, config: { custom: true, visit_fields: { timezone: "start" } } };
    const next = checkinBlock(old);
    assert.equal(next.config.custom, true);
    assert.equal(next.config.visit_fields.timezone, "start");
    assert.equal(next.config.visit_fields.end_timezone, "end_tz");
    assert.deepEqual(next.bindings.stamps, old.bindings.stamps);
    assert.equal(next.bindings.places.entity_id, "places");
    assert.deepEqual(checkinBlock({ ...old, ...next }), next);
  }
  const quick = { selection: { place: { entity_id: "places" }, source: { entity_id: "plan" }, label: "Mine", place_field: "stop" },
    items: [{ action: "footprint", target: { entity_id: "footprints" }, bindings: { photos: { entity_id: "personal" } } }] };
  const also = checkinBlock({ config: { toolbar: { zones: { quick } } } }).config.toolbar.zones.quick;
  assert.deepEqual(also.items[0].bindings.photos, quick.items[0].bindings.photos);
  assert.equal(also.selection.timezone, "start_tz");
  assert.equal(also.selection.label, "Mine");
  assert.equal(also.selection.place_field, "stop");
  assert.equal(Object.hasOwn(quick.selection, "timezone"), false);
});

Deno.test("A new trip ships four distinct transparent motifs and covers, an old one reuses only available art", () => {
  const titles = ["清水寺", "伏见稻荷大社", "岚山", "奈良公园"];
  const styles = titles.map(title => placeCheckin({ checkin }, title));
  const art = (entity_id: string) => ({ entity_id, type_id: "buckyos.asset-ref", parent_id: "trip-art" });
  assert.equal(new Set(styles.map(style => style.motif!.entity_id)).size, 4);
  assert.equal(new Set(styles.map(style => style.cover!.entity_id)).size, 4);
  assert(styles.every(s => s.tz === "Asia/Tokyo" && s.motif!.tint && s.notes?.arrive && s.notes.leave));
  assert.deepEqual(styles.map(s => s.palette!.accent), ["#B93B24", "#A1331A", "#26684F", "#845123"]);
  assert.deepEqual(installedCheckin(styles.flatMap(s => [art(s.motif!.entity_id), art(s.cover!.entity_id)])), checkin);
  const old = installedCheckin([art("art-kyoto-tram"), { ...art("art-kyoto-deer"), parent_id: "custom" }]);
  assert.deepEqual(old.by_title!.岚山.motif, { entity_id: "art-kyoto-tram" });
  assert.equal(old.by_title!.岚山.cover, undefined);
  assert.equal(old.by_title!.奈良公园.motif, undefined);
});

Deno.test("0.1.12 ordering, shared stops and ambiguous identities", () => {
  const groups = [{ group_id: "a", title: "A" }, { group_id: "b", title: "B" }, { group_id: "c", title: "B" }];
  const roster = [
    row("alice", { user_id: "alice", did: "did:bns:alice" }),
    row("bob", { user_id: "bob", did: "did:bns:bob" }),
    row("other", { user_id: "bob", did: "did:bns:other" }),
  ];
  const result = mapRows([
    row("meal", { group: "共同", time: "18:00" }),
    row("b", { group: "A", time: "12:00", order: 3, route: "北线", members: ["alice", "did:bns:alice"] }),
    row("a", { group: "a", period: "noon", order: 4, route: "北线" }),
    row("c", { group: "B", period: "morning" }),
    row("d", { members: ["bob"], time: "12:00", order: 4 }),
    row("e", { member_names: "Alice", time: "12:00" }),
  ], roster, groups, {});
  assert.deepEqual(result.items.map(r => r.record_id), ["c", "b", "a", "d", "e", "meal"]);
  const byId = Object.fromEntries(result.items.map(item => [item.record_id, item.next]));
  assert.deepEqual(byId.b.group_ids, ["a"]);
  assert.deepEqual(byId.b.members, ["did:bns:alice"]);
  assert.equal(byId.a.audience, "members");
  for (const id of ["c", "d", "e"]) assert.equal(byId[id].audience, "pending");
  assert.equal(result.changes.some(c => c.record_id === "d" && c.field_id === "members"), false);
  assert.deepEqual(result.shared, ["meal"]);
  assert.deepEqual(result.routes.map(r => r.values.filter), [{ legacy_route: "北线" }]);
  const days = mapRows([
    row("later", { date: "D10", time: "07:00" }),
    row("early", { date: "D2", time: "12:00" }),
    row("first", { date: "2026-12-03", time: "09:00" }),
  ], [], [], {}, "2026-12-01");
  assert.deepEqual(days.items.map(r => r.record_id), ["first", "early", "later"]);
});

Deno.test("custom clauses survive switching to route presets", () => {
  const custom = { op: "cmp", field_id: "kind", operator: "eq", value: "transport" };
  const legacy = { op: "cmp", field_id: "route", operator: "eq", value: { $param: "route" } };
  const old = { op: "and", args: [{ op: "and", args: [legacy, custom] }] };
  assert.deepEqual(upgradeFilter(old), { op: "and", args: [...filter.args, custom] });
});

Deno.test("0.1.20 Overview updates the stock phone viewport and leaves custom layouts and filters in place", () => {
  const source = { entity_id: "plan" }, def_ref = { entity_id: "html" };
  const table = { payload: { source_ref: source, view: { type: "html" }, config: { mode: "plan" }, def_ref } };
  const map = { payload: { kind: "map", config: { list: { entity_id: "overview-table" }, colors: { D1: "#fedcba" } },
    bindings: { stops: { ...source, selector: { kind: "table_query" } } } } };
  const selection = { source, label: "Link" };
  const page = { payload: { config: { reading: { title: "Owner" }, toolbar: { zones: { quick: { selection } } } } } };
  const target = { entity_id: "places-map" };
  const phone = { anchor: "bottom-left", dx: 8, dy: 8, w: 210, h: 52 };
  const bar = { placement: { viewport: { w: 825, h: 68, phone } }, content: { payload: {
    config: { mode: "bar", map: target }, def_ref, bindings: { stops: source },
  } } };
  const update = phoneUpdates(table, page, map, bar);
  assert.deepEqual(update.map, { ...phoneMap, ...map.payload.config });
  assert.deepEqual(update.config.toolbar.zones.quick.selection, { ...selection, map: target });
  assert.deepEqual(update.config.extend_to_edges, target);
  assert.deepEqual(update.config.reading, page.payload.config.reading);
  assert.deepEqual(update.placement.viewport, { w: 825, h: 68, phone: phoneBar });
  assert.equal(bar.placement.viewport.phone.w, 210);
  phone.dx = 37;
  assert.deepEqual(phoneUpdates(table, page, map, bar).placement, bar.placement);
  assert.deepEqual(phoneUpdates(table, { payload: { config: update.config } }, { payload: { ...map.payload, config: update.map } },
    { ...bar, placement: update.placement }), update);
  assert.throws(() => phoneUpdates(table, page, { payload: { ...map.payload, bindings: {} } }, bar), /Custom Overview bindings/);
});

Deno.test("mobile album defaults are confined to the two phone entries and never replace a custom value", () => {
  const creates = new Map(upgradeDefinitions().filter(op => op.op === "entity.create").map(op => [op.entity_id, op]));
  const warnings: string[] = [];
  for (const id of ["page-photos", "photos", "all-photos"] as const) {
    const target = creates.get(id)!;
    const parent = String(target.parent_id);
    const original = target.payload as { config: Record<string, unknown> };
    const key = Object.keys(photoDefaults[id])[0];
    const config = { ...original.config, picks: [{ object_id: "original", manual: true, note: "记得", frame: "dark" }] };
    const old = { ...original, config: { ...config } };
    Reflect.deleteProperty(old.config, key);
    const updated = phonePhotoUpdate(id, parent, old, warnings);
    assert.deepEqual(updated, config);
    assert.deepEqual(phonePhotoUpdate(id, parent, { ...old, config: updated }, warnings), config);
    assert.equal(Object.hasOwn(old.config, key), false);
    const custom = { ...old, config: { ...old.config, [key]: false } };
    assert.deepEqual(phonePhotoUpdate(id, parent, custom, warnings), custom.config);
    assert.equal(warnings.pop(), `${id}.config.${key}: custom value retained`);
    assert.equal(phonePhotoUpdate(id, "another-page", original, warnings), undefined);
    assert.equal(warnings.pop(), `${id}: moved or modified`);
  }
  assert.deepEqual(warnings, []);
  const source = { view: { type: "directory" }, source_ref: { entity_id: "another-dir" } };
  assert.equal(phonePhotoUpdate("photos", "page-photos", source, warnings), undefined);
  assert.deepEqual(warnings, ["photos: moved or modified"]);
  for (const id of ["materials-1", "stamps"]) {
    assert.equal(Object.hasOwn((creates.get(id)!.payload as { config: object }).config, "mobile_album"), false);
  }
});

Deno.test("Team Trip keeps its Notes page, independent preference table and surface shortcuts", () => {
  const creates = new Map(upgradeDefinitions().filter(op => op.op === "entity.create").map(op => [op.entity_id, op]));
  const payload = (id: string) => creates.get(id)!.payload as Record<string, unknown>;
  assert.deepEqual(creates.get("notes-wall"), notesWall);
  assert.equal(notesWall.placement.viewport.fill, "primary");
  assert.equal(notesWall.payload.layout.mode, "free");
  assert.equal(payload("page-tips").content_folder_id, "page-tips-content");
  assert.deepEqual(payload("page-tips").layout, { mode: "flow" });
  const config = payload("page-tips").config as Record<string, unknown>;
  assert.deepEqual(config.default_note_wall, { entity_id: "notes-wall" });
  assert.deepEqual(config.extend_to_edges, config.default_note_wall);
  assert(config.context_actions);
  assert.deepEqual(payload("tips-1").source_ref, { entity_id: "tips" });
  assert.equal(creates.has("places-wish-w"), false);
  assert.equal(creates.has("itinerary-wish-w"), false);
  assert.equal((payload("organizer").config as Record<string, unknown>).agent_tasks, true);
  const overview = payload("page-itinerary").config as { toolbar: { zones: { quick: { items: { action: string; target: unknown }[] } } } };
  assert.deepEqual(overview.toolbar.zones.quick.items.find(i => i.action === "note")?.target, { entity_id: "page-tips" });
  const template = JSON.parse(Deno.readTextFileSync(new URL("./aiws-manifest.json", import.meta.url))).workspace_templates[0];
  assert(!template.meta.migration.surfaces.includes("page-tips"));
  assert(!template.meta.migration.defaults["page-tips"].includes("default_note_wall"));
});

Deno.test("0.1.24 only migrates direct note views in outline order and skips modified pages", () => {
  const page = { entity_id: "page-tips", kind: "surface", parent_id: "surfaces", layout: { mode: "flow" }, content_folder_id: "page-tips-content" };
  const tips = { entity_id: "tips-1", parent_id: page.entity_id, view_type: "table", source_id: "tips", order_key: "b" };
  const cell = (entity_id: string, source_id: string) => ({ entity_id, source_id, parent_id: page.entity_id, view_type: "note" });
  const rest = [
    { entity_id: page.content_folder_id, parent_id: "canvas-content", system: "surface_content", surface_id: page.entity_id },
    { entity_id: "tips", parent_id: page.content_folder_id, type_id: "buckyos.table-source" },
    ...["first", "second", "unplaced"].map(entity_id => ({
      entity_id, type_id: "buckyos.annotation", annotation_kind: "note", parent_id: page.content_folder_id,
    })),
    { entity_id: "reply", annotation_kind: "note", target_id: "first" },
    cell("z", "first"), cell("a", "second"), { ...cell("day", "first"), parent_id: "trip-day-1" },
  ];
  const stock = [page, tips, ...rest];
  const warnings: string[] = [];
  const details = new Map<string, object>();
  for (const e of rest) {
    if ("source_id" in e) details.set(e.entity_id, { content: { key_revs: { source_ref: 1 },
      payload: { source_ref: { entity_id: e.source_id, version: { mode: "live_head" } } } }, life_rev: 1 });
    if ("annotation_kind" in e) details.set(e.entity_id, { type_id: "buckyos.annotation", scope: "shared",
      content: { payload: { kind: "note", ...("target_id" in e ? { target: { entity_id: e.target_id } } : {}) } } });
  }
  const plan = (rows: object[], config = {}) => planNotes(rows, config, { layout: "cards" }, warnings, details);
  const result = plan(stock)!;
  assert.deepEqual(result.move.map(m => [m.entity_id, m.source_id, m.slot]), [["z", "first", "s0"], ["a", "second", "s1"]]);
  for (const id of ["first", "reply", "unplaced", "day", "tips-1"]) assert(result.preserve.includes(id));
  assert.equal(plan([...stock, { ...notesWall, kind: notesWall.payload.kind }], notesDefaults), undefined);
  assert.deepEqual(warnings, []);
  for (const rows of [
    [...stock, { entity_id: "notes-wall", kind: "group" }],
    [page, { ...tips, source_id: "places" }, ...rest],
    [page, { ...tips, parent_id: "page-prep" }, ...rest],
    [{ ...page, layout: { mode: "free" } }, tips, ...rest],
    [...stock, { ...cell("custom", "first"), placement: { x: 30 } }],
  ]) {
    assert.equal(plan(rows), undefined);
    assert(warnings.pop());
  }
  assert.equal(plan(stock, { extend_to_edges: { entity_id: "tips-1" } }), undefined);
  assert(warnings.pop());
  details.set("action", { content: { key_revs: { source_ref: 1 },
    payload: { source_ref: { entity_id: "reply", version: { mode: "live_head" } } } }, life_rev: 1 });
  details.set("custom", { content: { key_revs: { source_ref: 2 },
    payload: { source_ref: { entity_id: "unplaced", version: { mode: "live_head" } } } }, life_rev: 1 });
  assert.equal(plan([...stock, cell("alias", "first"), cell("action", "reply"), cell("custom", "unplaced")])?.move.length, 2);
  assert.deepEqual(warnings, ["alias: duplicate source", "action: not a discussion root", "custom: unreadable or changed source retained"]);
});

Deno.test("share targets are added once, for the tables and directories that are there", () => {
  const ids = new Set(["places", "photos-d"]);
  const [op] = shareUpdate({ payload: { config: { tags: ["旅游"] } } }, ids);
  assert.deepEqual(op, { op: "entity.set_props", entity_id: "root", key: "config", props: { share_targets: shareTargets }, expect: { share_targets: 0 } });
  assert.deepEqual(shareUpdate({ payload: {} }, new Set(["places"]))[0].props.share_targets.map((t: { id: string }) => t.id), ["place"]);
  assert.deepEqual(shareUpdate({ payload: { config: { share_targets: [] } } }, ids), []);
  assert.deepEqual(shareUpdate({ payload: { config: {} }, key_revs: { "p:config.share_targets": 7 } }, ids), []);
  assert.deepEqual(shareUpdate({ payload: {} }, new Set()), []);
});

// Run only against start-backend.mjs with the preserved 0.1.12 package.
// AIWS_UPGRADE_TEST_PORT=… AIWS_UPGRADE_NFS_PORT=… deno test --allow-env --allow-net upgrade_test.ts
const port = Deno.permissions.querySync({ name: "env", variable: "AIWS_UPGRADE_TEST_PORT" }).state === "granted" &&
  Deno.env.get("AIWS_UPGRADE_TEST_PORT");
Deno.test({
  name: "0.1.12 conversion with a live service, conflict, lost reply, copy, export and rollback",
  ignore: !port,
  async fn() {
    const call = connect("http://127.0.0.1:" + port + "/kapi/aiworkspace", "tok-alice");
    const { workspace_id } = await call("ext.create_from_template", {
      pkg_id: "team-trip.buckyos.bns.did", template_id: "team-trip",
      data: { destination: { name: "Kyoto" }, members: [{ name: "A", user_id: "alice" }] },
    });
    const ws = { workspace_id };
    const read = (entity_id: string, target = ws) => call("doc.read", { ...target, entity_id });
    const rows = async (entity_id: string, target = ws) => (await call("doc.read", {
      ...target, entity_id, selector: { kind: "table_query", tree: false },
    })).content.rows;
    const info = () => call("ws.get_info", ws);
    const { epoch, from_template } = await info();
    assert.equal(from_template.version, "0.1.12");
    const commit = async (operations: unknown[]) => {
      const result = await call("doc.commit", { ...ws, epoch, protocol_version: "1.3",
        idempotency_key: crypto.randomUUID(), operations });
      assert.equal(result.status, "accepted", JSON.stringify(result));
    };
    const previous = await read("overview-table");
    const organizer = (await read("organizer")).content.payload;
    const toolbar = structuredClone(organizer.config.toolbar);
    toolbar.zones.quick.selection.value = "D1";
    const custom = { op: "cmp", field_id: "kind", operator: "eq", value: "visit" };
    const oldFilter = { op: "and", args: [previous.content.payload.filter, custom] };
    const oldDay = { op: "cmp", field_id: "date", operator: "eq", value: "D1" };
    await commit([
      { op: "table.insert_records", source_id: "places", records: [row("park", { title: "Park", lat: 0, lon: 0 })] },
      { op: "table.insert_records", source_id: "plan", records: [
        row("meal", { title: "Dinner", date: "D1", time: "18:00", group: "共同" }),
        row("walk", { title: "Park", date: "D1", time: "11:00", place: "park", group: "unknown", route: "河线" }),
      ] },
      { op: "table.insert_records", source_id: "bookings", records: [row("ticket", { title: "Ticket" })] },
      { op: "table.insert_records", source_id: "booking-links", records: [
        row("link", { title: "Reserved", booking: "ticket", item: "walk" }),
      ] },
      { op: "entity.set_keys", entity_id: "overview-table", keys: [
        { key: "filter", value: oldFilter, expect: { rev: previous.content.key_revs.filter } },
      ] },
      { op: "entity.create", entity_id: "trip-day-1-content", type_id: "buckyos.container",
        parent_id: "canvas-content", order_key: "z",
        payload: { kind: "folder", system: "surface_content", surface_id: "trip-day-1" } },
      { op: "entity.create", entity_id: "trip-day-1", type_id: "buckyos.container", parent_id: "surfaces", order_key: "z",
        payload: { kind: "surface", title: "Day 1", layout: { mode: "flow" }, content_folder_id: "trip-day-1-content",
          config: { toolbar, context_actions: organizer.config.actions, custom: "retain" } } },
      { op: "entity.create", entity_id: "trip-day-1-nav", type_id: "buckyos.cell", parent_id: "trip-day-1", order_key: "a",
        payload: { ...organizer, config: { ...organizer.config, mode: "day", day: 1 } } },
      { op: "entity.create", entity_id: "trip-day-1-plan", parent_id: "trip-day-1", type_id: "buckyos.cell",
        order_key: "z", placement: { x: 0, y: 700, w: 300, h: 200 }, payload: {
          view: { type: "table" }, source_ref: { entity_id: "plan" }, filter: oldDay,
          config: { fixed_day: 1, layout: "cards", stop_order: true },
        } },
    ]);
    const groups = await call("acl.groups", ws);
    const start = await info();
    for (const failure of [
      { detail: "container kind must be folder, surface, group or a control" },
      { errors: [{ sub_code: "CHILD_NOT_ALLOWED", detail: "buckyos.container cannot be a child of page-tips", op_index: 0 }] },
    ]) {
      await assert.rejects(upgrade((method, params) => method === "doc.prepare"
        ? Promise.resolve({ status: "rejected", ...failure })
        : call(method, params), workspace_id), /Update AI Workspace.*Annotations/);
    }
    const first = await upgrade(call, workspace_id);
    assert.equal(first.status, "preview");
    assert(first.add.includes("notes-wall"));
    assert(first.add.includes("booking-notes-1"));
    assert.deepEqual(first.bookings.roots, ["ticket"]);
    assert.equal((await info()).head_seq, start.head_seq);
    assert.deepEqual((await read("overview-table")).content.payload.filter, oldFilter);
    await commit([{ op: "table.set_values", source_id: "plan", values: [
      { record_id: "walk", field_id: "note", value: "keep", expect: { rev: 0 } },
    ] }]);
    await assert.rejects(upgrade(call, workspace_id, first.digest), /Preview changed/);
    const second = await upgrade(call, workspace_id);
    await assert.rejects(upgrade(async (method, args) => {
      if (method === "doc.commit") {
        await commit([{ op: "table.set_values", source_id: "plan", values: [
          { record_id: "meal", field_id: "time", value: "17:00", expect: { rev: start.head_seq } },
        ] }]);
      }
      return call(method, args);
    }, workspace_id, second.digest), /REVISION_CONFLICT/);
    assert.equal((await read("plan")).content.payload.tree, undefined);
    const preview = await upgrade(call, workspace_id);
    let commit_id;
    await assert.rejects(upgrade(async (method, args) => {
      const result = await call(method, args);
      if (method === "doc.commit") {
        assert.equal(result.status, "accepted", JSON.stringify(result));
        commit_id = result.commit_id;
        throw Error("lost reply");
      }
      return result;
    }, workspace_id, preview.digest), /lost reply/);
    assert.equal((await upgrade(call, workspace_id, preview.digest)).status, "already_converted");
    assert.equal((await info()).head_seq, preview.head_seq + 1);
    assert.deepEqual(await call("acl.groups", ws), groups);
    assert.deepEqual((await read("overview-table")).placement, previous.placement);
    assert.deepEqual((await read("overview-table")).content.payload.filter.args.at(-1), custom);
    const day = (await read("trip-day-1-plan")).content.payload;
    assert.equal(day.config.fixed_day, 1);
    assert.equal(day.config.stop_order, undefined);
    assert.deepEqual(day.filter.args.at(-1), oldDay);
    const surface = (await read("trip-day-1")).content.payload.config;
    assert.equal(surface.custom, "retain");
    assert.equal(surface.context_actions.record.length, 2);
    assert.equal(surface.toolbar.zones.quick.selection.value, "D1");
    const navigation = (await read("trip-day-1-nav")).content.payload;
    assert.equal(navigation.config.mode, "day");
    assert.equal(navigation.config.day, 1);
    assert.equal(navigation.bindings.routes.entity_id, "trip_routes");
    async function verify({ workspace_id }: Awaited<ReturnType<typeof call>>) {
      const target = { workspace_id };
      assert.deepEqual((await read("page-tips", target)).content.payload.config.default_note_wall, { entity_id: "notes-wall" });
      assert.equal((await read("notes-wall", target)).parent_id, "page-tips");
      assert.equal((await read("page-bookings", target)).content.payload.layout.mode, "flow");
      assert.equal((await read("bookings", target)).content.payload.tree.parent_field, "parent");
      const activities = await rows("plan", target);
      assert.equal(activities.length, 2);
      const walk = activities.find((r: {record_id: string}) => r.record_id === "walk").values;
      assert.equal(walk.note, "keep");
      assert.equal(walk.audience, "pending");
      assert.equal(walk.group, "unknown");
      assert.equal(walk.place.selector.record_id, "park");
      assert.equal(walk.place.workspace_id, undefined);
      assert.equal((await rows("trip_routes", target)).length, 2);
      assert.equal((await rows("booking-links", target))[0].values.item.selector.record_id, "walk");
      assert.equal((await read("planning", target)).content.payload.bindings.routes.entity_id, "trip_routes");
      assert.equal((await read("trip-day-1-plan", target)).content.payload.source_ref.entity_id, "plan");
      const map = (await read("places-map", target)).content.payload;
      assert.equal(map.bindings.stops.selector.cell_id, "overview-table");
      assert.equal(map.bindings.photos.entity_id, "photos-d");
      assert.deepEqual(map.config.place_detail, placeDetail);
      assert.equal((await read("places", target)).content.payload.config.checkin.media.entity_id, "place_media");
      assert.equal((await read("footprints-passport", target)).content.payload.config.visit_fields.end_timezone, "end_tz");
      assert.equal((await read("trip-day-1-plan", target)).content.payload.config.item_fields.timezone, "start_tz");
    }
    await verify(ws);
    await verify(await call("ws.clone", ws));
    const nfs = "http://127.0.0.1:" + Deno.env.get("AIWS_UPGRADE_NFS_PORT") + "/bucket/v1/";
    const { download: d } = await call("doc.export", { ...ws, mode: "share", self_contained: true });
    const data = await fetch(nfs + d.bucket_id + "/" + d.key + "?token=" + encodeURIComponent(d.token));
    assert(data.ok);
    const bucket_id = "user/aiworkspace/alice/exports", key = crypto.randomUUID() + ".bcanvas";
    const upload = await fetch(nfs + bucket_id + "/" + key, { method: "PUT", body: await data.arrayBuffer() });
    assert(upload.ok, await upload.text());
    await verify(await call("ws.import", { bucket_id, key, semantics: "new" }));
    const undo = await call("doc.undo", { ...ws, epoch, commit_id, idempotency_key: "rollback" });
    assert.equal(undo.status, "accepted", JSON.stringify(undo.conflicts || undo.errors));
    assert.equal((await read("plan")).content.payload.tree, undefined);
    assert.deepEqual((await read("overview-table")).content.payload.filter, oldFilter);
    assert.equal((await rows("plan")).length, 2);
    const redo = await call("doc.undo", { ...ws, epoch, commit_id: undo.commit_id, idempotency_key: "redo" });
    assert.equal(redo.status, "accepted", JSON.stringify(redo.conflicts || redo.errors));
    await verify(ws);
  },
});

Deno.test("Bookings composes a shared note, a summary tree and a filtered view of the same todos", () => {
  const creates = new Map(upgradeDefinitions().filter(op => op.op === "entity.create").map(op => [op.entity_id, op]));
  const flow = [...creates.values()].filter(op => op.parent_id === "page-bookings" && !op.placement);
  assert.deepEqual(flow.map(e => e.entity_id), ["booking-notes-1", "bookings-1", "bookings-todos"]);
  assert.equal(creates.get("booking-notes")!.type_id, "buckyos.richtext");
  assert.equal(creates.get("order-sources")!.schema_id, "buckyos.order@1");
  assert.deepEqual((creates.get("private-files")!.payload as {meta: object}).meta, { private: true });
  const block = creates.get("bookings-1")!.payload as { view: object; source_ref: object; config: Record<string, unknown> };
  assert.deepEqual(block.view, { type: "table" });
  assert.deepEqual(block.source_ref, { entity_id: "bookings" });
  assert.equal(block.config.layout, "cards");
  assert.equal(block.config.expand_depth, 1);
  assert(!block.config.tree_date_field);
  const table = creates.get("bookings")!.payload as { tree: object; config: object };
  assert.deepEqual(table.tree, { parent_field: "parent", order_field: "order" });
  assert.deepEqual(table.config, bookingConfig(true));
  assert.doesNotMatch(JSON.stringify(bookingConfig(false)), /"(quote|paid|currency|billing)"/);
  const todo = creates.get("bookings-todos")!.payload as { bindings: {items: {entity_id: string; selector: {filter: object}}}; config: {create_defaults: object} };
  assert.equal(todo.bindings.items.entity_id, "todos");
  assert.deepEqual(todo.config.create_defaults, { category: "booking" });
  assert.deepEqual(todo.bindings.items.selector.filter, { op: "or", args: [
    { op: "cmp", field_id: "booking", operator: "is_not_empty" },
    { op: "cmp", field_id: "category", operator: "eq", value: "booking" },
  ] });
});

Deno.test("upgrade preserves top-level order and links only verifiable review ids", () => {
  const prior = [row("z", { title: "F" }), row("a-b", { title: "F" })];
  const result = bookingRows(prior, [row("review-a-b", {}), row("review-missing", {}), row("review-F", {}),
    row("tickets", {}), row("collect", {}), row("review-z", { booking: "manual", category: "manual" })]);
  assert.deepEqual(result.order.map(r => r.record_id), ["z", "a-b"]);
  assert(result.order[0].value < result.order[1].value);
  assert.deepEqual(result.links, ["review-a-b"]);
  assert.deepEqual(result.changes.map(r => r.record_id), ["review-a-b", "review-a-b", "tickets"]);
  assert.deepEqual(result.changes[0].value.selector, { kind: "table_record", record_id: "a-b" });
});

Deno.test("place details bind one local presenter and album once, preserving custom fields and sources", () => {
  const blocks = new Map(upgradeDefinitions().filter(op => op.op === "entity.create").map(op => [op.entity_id, op.payload]));
  const map = blocks.get("places-map") as { config: object; bindings: object };
  const bar = blocks.get("trip-bar") as { config: object; bindings: object };
  const warnings: string[] = [];
  const upgraded = placeDetailUpdate(map, bar, true, warnings);
  assert.deepEqual(upgraded, {
    config: { ...map.config, place_detail: placeDetail },
    bindings: { ...map.bindings, photos: { entity_id: "photos-d" } },
  });
  assert.deepEqual(placeDetailUpdate({ ...map, ...upgraded }, bar, true, warnings), upgraded);
  const custom = { cover: "picture", actions: ["clear"], overview: { description: "history" } };
  const own = { ...map, config: { ...map.config, place_detail: custom }, bindings: { ...map.bindings, photos: { entity_id: "private" } } };
  const current = placeDetailUpdate(own, bar, true, warnings);
  assert.deepEqual(current.bindings, own.bindings);
  assert.deepEqual(current.config.place_detail, { ...custom, presenter: placeDetail.presenter });
  assert.deepEqual(placeDetailUpdate({ ...map, ...current }, bar, true, warnings), current);
  assert.equal(placeDetailUpdate(map, bar, false, warnings).config.place_detail.album, undefined);
  assert.deepEqual(warnings, []);
  for (const item of [
    { ...map, config: { place_detail: { presenter: { entity_id: "other" } } } },
    { ...map, config: { place_detail: false } },
    { ...map, bindings: { ...map.bindings, places: [{ entity_id: "places", workspace_id: "remote" }] } },
  ]) {
    assert.deepEqual(placeDetailUpdate(item, bar, true, warnings), {});
    assert.match(warnings.pop()!, /custom place detail or bindings retained/);
  }
});
