#### Export, share and refresh
Both modes of `doc.export {mode:"share"|"personal_backup",self_contained?}` require workspace owner access. The download (`bucket_id,key,token`) is available in the owner’s exports bucket for seven days. Use `GET https://<zonehost>/bucket/v1/<bucket_id>/<key>?token=<token>` or authorized `buckyos bucket get obj://bucket/<bucket_id>/<key> <file>`. Share exports omit collaboration history; personal backups keep it. Import with `buckyos bucket put` then `ws.import {obj_id,semantics:"new"|"restore",replace?}`. An account can instead supply its own exports `bucket_id,key`; the import consumes that upload. `ws.clone {workspace_id}` makes an independent copy of readable content with `cloned_from` provenance.

`ws.publish {entity_id}` or `buckyos aiws acl-edit publish <path>` requires manage and returns `https://aiws-<id>.<zonehost>/<workspace>/<name>` (`<id>` strips `ws_`). A receiving entity uses `payload.source={kind:"workspace",workspace_id,entity_id,mode:"live"}`, with `zone`/`url` for another Zone. A CSV/JSON/Markdown URL uses `{kind:"url",url}`. Tables need an ID column or `source.def.primary_key`. Only the owner sets the source; `run` on it allows refresh. Source-backed data is read-only. `proc.start {program:"source.refresh@1",params:{entity_id},idempotency_key}`, then poll `proc.get`. `refresh.interval_s` ≥900 enables scheduled refresh. Use `doc.source_query` to read URL table rows. Resolve names with `doc.resolve` and store references (`workspace_id,entity_id,mode,version?`). An object lists actions and risks under `declared.actions`; inspect its capabilities and ask before invoking writes. For an Agent-run fetch program see `aiworkspace_sync`.

#### Roles and access
Check `buckyos aiws acl show <path>`, `acl explain <path> --principal <who>`, `acl who @teachers`, `acl groups` and `acl audit` before and after changes. The nearest path layer wins, then person, groups/`@creator`, `@guest`/`@all`, then deny within the tier. Examples:
```sh
buckyos aiws acl-edit group-add teachers --title 老师 --workspace "$WS"
buckyos aiws acl-edit member-add teachers group:staff,bob --workspace "$WS"
buckyos aiws acl-edit set @teachers /data/成绩 --allow read,update --workspace "$WS"
buckyos aiws acl-edit set @all /data/工资 --deny read --workspace "$WS"
buckyos aiws acl-edit set @topic-a-friends /surfaces/topic-a --allow read,comment,update --workspace "$WS"
```
A canvas's Blocks show data from its content folder under `/data/canvas-content`, outside the canvas, so `acl-edit set|rm` on a canvas writes the same entry on its content folder, and on a canvas folder on the content folder of every canvas under it, in one change; the answer's `linked` lists them. Canvases made in the folder later are not covered: run the same `set` again after adding one (it is idempotent). What a canvas shows from outside its content folder, for example a table in `/data`, is not covered either: give each such object its own `read` entry (the share panel's “This canvas” does this by itself). Share a topic by its folder, not the whole workspace, to keep the other folders private. Members may be users, DIDs, `group:<system group>`, `contact:<your did>#<tag>` or `*`. List a group chat's people with `buckyos group members <group_did>` (`buckyos group list` lists the groups you are in). A person of another Zone (a group-chat member whose DID is not a user here) is added by DID: once that DID is in a group holding capabilities but neither manage nor run, they open the workspace link and sign in with their own DID, with no invitation; removing them ends their session, and after being added back they sign in again. To see the workspace under “Shared with me” in their own Zone, they open the link with the invited DID and keep “Remember this choice” selected. Their home Zone checks current access with the Zone hosting the workspace. Share a trip or project with everyone by granting the group the whole workspace (`set @<group> / --allow …`), not a single canvas, or the pages added later stay hidden from them. Visitor links require `acl-edit anonymous on`, `@guest` entries and `acl-edit entry-add <group> --methods guest`; an entry with another way in is an invitation only the owner makes in the share panel. Only the owner grants or revokes manage. Workspace packages and manager-created templates and clones preserve logical groups, group entries, `@all`/`@guest`/`@creator` and macro bindings. Member lists and individual entries are excluded; newly created groups are empty and anonymous access is off.

#### Toolbar, cover and preferences
Set shared settings using `entity.set_props` on `root`, `key:"config"` and `props:{toolbar:…}` (manage), or on a Surface (structure). `ws.get_info.settings` exposes shared settings. To choose the shared opening canvas, read the Surface ID and the root’s `p:config.default_surface` revision, then set `props:{default_surface:"<surface-id>"}` on root with that expectation. Use `null` to clear it. A link to a specific canvas takes precedence. Toolbar zones `title`, `collab` and `tools` take `hidden`, `locked`, `relation` (`inherit|append|override|hide`) and `items`. Items merge by ID or action/args; override replaces order, locked prevents personal switches. A macro button uses `{id:"today",action:"collab.macro",args:{wish:"<id>"},title:"今天的日记",icon:"calendar-plus"}`; a tool uses `block.insert` with `args.entry`. Hide and lock all three zones for App mode. The status bar stays visible. Hiding grants no access.

Import a PNG/JPEG/GIF/WebP/AVIF/BMP ≤8 MiB with `asset.import_object`, then set `config.cover:{object_id}` on root (manage), or `null` to remove it. `ws.list.cover` identifies the image at `/kapi/aiworkspace/asset/<workspace_id>/<object_id>`. Templates, clones and self-contained exports carry bytes. Exports omitting assets list missing covers. Shared settings travel with content and support undo; personal `user.get_prefs`/`user.set_prefs` stay with the person.

#### Receiving shares from other Apps
`share_targets` in the root's `config` (manage; at most 8) lists what the workspace takes when the user shares something with BuckyOS from another App on the phone. Set it with `entity.set_props` on `root`, or use “接收分享” in the workspace settings. Read the current list first and write it back whole, keeping the other entries:

```json
[{"id":"links","title":"存到链接","selectors":[{"mime":"text/uri-list"}],"to":"table","target":{"entity_id":"<table>"},"fields":{"title":"/title","link":"/url","note":"/text"}},
 {"id":"photos","title":"传到照片","selectors":[{"mime":["image/*","video/*"]}],"to":"directory","target":{"entity_id":"<directory>"}}]
```

A selector sees text as `text/plain`, a link as `text/uri-list`, a file as its own type and `objType:"cyfile"`, and a Google Maps place as a link with `schema:"https://ndn.buckyos.org/schemas/place/v0.json"` (`/data/value/name`, `/data/value/address`, `/data/value/geo/lat`, `/data/value/geo/lon`). `to:"table"` takes one item: the keys of `fields` are the table's field ids, and the user checks the row before it is added. `to:"directory"` takes several files and no `fields`. The entry shows only to people who may add to that table or directory. A template's `root.config` carries the list to new workspaces.

#### Reading and theme
Read the Surface and root configuration with key revisions before editing. Use `entity.set_props` with an expectation on each changed property. Surface `config.reading` and `config.theme` require structure. Root theme requires manage. For a split page, set `reading.regions` to `[{"layout":"split","items":[{"entity_id":"agenda-view"},{"entity_id":"venue-map"}]}]`. Each referenced Cell or data control must belong directly to that Surface and occur once. Use `single` for one column and `columns` for equal widths. An optional `nav` contains Surface references with `label`, `icon`, `art` and an optional direct child `target:{entity_id}`. `header.title_field` reads `{entity_id,record_id,field_id}`. `header.details` accepts fields and `{entity_id,aggregate:"count"}` from readable tables. Provide a static `header.title` as fallback. Keep the original placement, Day text, selections and record IDs. Ordinary Blocks can show their creator with `theme.creators:true`. Replies keep their own authors.

Use `template list` to identify the artwork or upgrade source in this owner’s library. Installing a newer package leaves existing workspaces unchanged. `ext.upgrade` applies to existing definitions. For legacy workspaces with placeholders (including Team Trip 0.1.8 and 0.1.9), inspect the template’s `meta.migration` and let a manager preview the mapping first.

```sh
buckyos aiws template migrate "$PKG#$TEMPLATE" --workspace "$WS"
buckyos aiws template migrate "$PKG#$TEMPLATE" --workspace "$WS" \
  --expect-digest "$DIGEST" --expect-epoch "$EPOCH" --expect-head-seq "$HEAD_SEQ"
```

Review `changes` and `warnings` with the owner before the second call. Pass `digest`, `epoch` and `head_seq` from that exact preview. Preview again after conflicts and keep ambiguous matches for manual review. Retain the returned commit ID for rollback. A theme import is a separate operation.

For Team Trip 0.1.25 the Notes wall needs a structural upgrade. On a self-contained backup imported as a new workspace, use the matching source tree and run `deno run --allow-env=AIWS_TOKEN --allow-net src/tools/buckyos-agent/aiws-packages/team-trip/upgrade.ts --endpoint "$AIWS_ENDPOINT" --workspace "$WS"` with the owner's AIWS token in the environment. Review `add`, `move`, `preserve`, `update` and `warnings`. Only directly placed note Cells move. Keep the `tips` table, unplaced annotations, Day mirrors, source IDs and ACL. After approval repeat the command with `--apply "$DIGEST"` from that preview. Preview again if the workspace, epoch, head or ACL changes. Verify that a repeated preview has no changes and check warnings for skipped custom layouts. Use a fresh preview and approval on the original workspace.

For Team Trip 0.1.26 use the same preview procedure for Bookings. A standard page gets shared notes, a tree on the original table, attachment directories, an order source and a filtered task Block. Verify the existing root order, accounting setting, linked reviews and unchanged IDs. Inspect the reported custom layouts, bindings or fields and keep them intact. Compare the preview's epoch, head sequence and ACL revision before applying its digest. Repeating the operation on the copy should report no changes. Installing the package leaves existing workspaces intact.

For an existing trip, preview art with `ext.add_from_template` and `{"workspace_id":"ws_example","pkg_id":"team-trip.buckyos.bns.did","template_id":"team-trip","parent_id":"data","theme_only":true,"expect_theme_rev":0,"dry_run":true}`. Substitute the real ID and the revision from `doc.read` on root at `content.key_revs["p:config.theme"]` (zero if absent). Both calls require workspace manage, root read and update, and structure on data. Show the merged theme and previews to the owner. After confirmation set `dry_run` to false, pass the preview's `digest` and `theme_rev` as `expect_digest` and `expect_theme_rev`, and include the chosen `variant`. Preview again on a revision conflict. Enabling reading on the Overview is a separate choice.

Set `theme.variant` to a declared palette or `plain`. The workspace and Surface supply tokens, then `config.look` selects a named style of the matching type, then instance tokens apply. Use `theme.art[variant][slot]={entity_id}` for a readable image asset up to 512 KiB. A null slot suppresses the image. Check export rights and inspect the copy without the original folder. For a custom heading or body font use `theme.fonts.heading` or `theme.fonts.body` with `{family,url}`. Use an HTTPS URL that permits cross-origin font access. Only the reference travels with the template. Check offline fallback and printing. Avoid private or expiring addresses.

#### Safe links on a trip
The team-trip `companions` group has broad rights, including export, from the root. Member filters, hidden columns, alternate phone views and a collapsed Block do not restrict access. Shared orders show status, dates, coverage and the person responsible. With expense tracking enabled, the group can also see currency, quotes, paid amounts and budgets. Record only amounts the owner intends to share. Keep passports, tickets, confirmation codes, payment credentials, receipt thumbnails and direct file URLs out of shared data, links, prompts and exports. On a 0.1.26 workspace the owner can use the record form to attach a private receipt or link an existing cyorder. The order source and the private directory have separate direct grants covering the entire respective source. Assigning a record leaves both grants unchanged. Keep those sources out of control bindings, wishes, agent reads and shared copies. Use the ordinary shared directory only for files the user explicitly chooses to share.

For a Day created with `content.md`, check the control bindings against the current workspace. Set `READER` to an actual companion's principal ID. Check each intended reader and both the Block and its underlying source. A manager runs the ACL checks. Only add the public map link once the checks pass.

```bash
buckyos aiws stat trip-day-1 --workspace "$WS"
buckyos aiws read places-map --workspace "$WS"
buckyos aiws acl explain places-map --principal "$READER" --workspace "$WS"
buckyos aiws acl explain places --principal "$READER" --workspace "$WS"
buckyos aiws acl explain plan --principal "$READER" --workspace "$WS"
buckyos aiws acl explain choices --principal "$READER" --workspace "$WS"
buckyos aiws acl explain footprints --principal "$READER" --workspace "$WS"
```

```bash
buckyos aiws add trip-day-1 --text "[Open map](entity:places-map)" --id trip-day-1-map-link --workspace "$WS"
buckyos aiws read trip-day-1-map-link --workspace "$WS"
```

An `entity:` Markdown link becomes an `object_link`. It navigates to the original object with the reader's rights. Use `object_embed` only for an authorized Cell that must appear inline. It creates a strong reference. Map containers take links. For a discussion place another note Cell on the same annotation. For photos bind the existing directory and filter its view. If access disappears or the target is deleted, show that it is unavailable and omit cached content.

Keep Overview as the shared start page during the trip. The final to-do opens or creates the memories canvas. Only after approval should a manager select a shareable cover and make it the home page. Verify `ws.get_info.settings`, the selected cover and the to-do state after publication.

#### Footprint audiences
Give companions read, append and comment rights on the footprint table. Deny update, delete, structure and export there so they can maintain only their own statements. Keep the organizer's designated stamp directory read-only for members, allow export of approved images and mark its metadata with `footprint_stamps: true`. Public templates carry an empty footprint table. Check directories separately for private files. For an external copy strip names, coordinates and original files as needed, and compute a new object ID. Obtain separate consent before aggregating a person's travel history.

For check-in postcards, verify that the author can save the full PNG and a companion without table `export` can only preview it. Test the original image link again after revoking access. Keep the postcard out of redacted copies and album attachments. Add the photograph to the trip album only when its author chooses to share it. See the version and permission checks in `src/frame/aiworkspace/schemas/standard-tables.md`.
