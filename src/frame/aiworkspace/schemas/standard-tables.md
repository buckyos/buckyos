# Standard business tables

The to-do, calendar, place, footprint and order schemas use ordinary TableSources with a `schema_id`.
The WebSDK exports the matching field definitions in `src/aiws_schedule.ts` and `src/aiws_order_record.ts`.
The core checks field ids and types when a standard table is created. Standard fields retain their id and type
through later schema changes. Most tables allow extra columns. The order source below keeps an immutable history.
The store verifies CYFS orders on admission and package import.

## `buckyos.todo@1`

| field_id | type | rule |
| --- | --- | --- |
| `title` | text, required | the table's `title_field_id` |
| `status` | select, required | new records take the schema default (initially `todo`) when this field is omitted. The option list is the board's columns, in order; option `done` means completed (initial options `todo`, `doing`, `done`) |
| `due` | date, nullable | |
| `order` | text, nullable | an order key (`order_key::check_order_key`): the list / column order, one per record so concurrent moves of different cards do not conflict |
| `done_at` | datetime, nullable | set when completed |
| `ext` | json, nullable | extension fields, see below |

`status`: a to-do is **closed** when its status is `done` or `skipped` (“not applicable”: an option a table may add; it
is no completion — `done_at` stays empty — but the item no longer counts as open, is not overdue and is not reminded).
An option may carry a `color` (`#rrggbb` or `accent`, `green`, `amber`, `red`, `blue`, `purple`, `gray`) and an `icon`
(`circle`, `half`, `check`, `dash`, `star`, `flag`, `clock`, `pause`, `question`, `bed`, `plane`, `ticket`, `utensils`, or `{ entity_id }` of an image of the
Workspace): how the status is drawn where the check box is (`table.add_option` / `table.update_option`).

`due` may be relative to the table's base date (`D-3`, see “Relative dates” below); it then counts as overdue by the
date it computes to, and not at all while the base date is unknown.

Two **optional standard fields** — a to-do table may have them, and then they have these types (the control adds them
the first time they are needed; `table.delete_field` takes them away again like any other field):

| field_id | type | rule |
| --- | --- | --- |
| `parent` | object_ref, nullable, `ref_purpose: "record"`, `ref_table`: the table itself | the item this one is a subtask of. The table then declares `tree: { parent_field: "parent", order_field: "order" }` (README “Tree tables”) |
| `assignee` | person, `multiple`, nullable | the people the item is given to (principal ids). The first of them that is an account and may read the table is reminded; `ext.assignee` is the older, single form and is read after it |

`ext` keys with a meaning (others are kept as they are): `priority` (`low` \| `normal` \| `high` \| `urgent`), `tags`
(≤ 32 strings of ≤ 64 characters), `assignee` (string ≤ 256; an account's user id is reminded), `reminders` (as on the
calendar, counted back from 09:00 of the due date), `source` (object ≤ 4 KiB).

The add-record form asks only for missing required fields, including hidden fields. A new standard to-do needs only its title when its status has a default.

## `buckyos.calendar@1`

| field_id | type | rule |
| --- | --- | --- |
| `title` | text, required | the table's `title_field_id` |
| `all_day` | boolean, nullable | absent = false |
| `start` | datetime, nullable | a timed event's start; required when not `all_day`, absent when `all_day` |
| `end` | datetime, nullable | a timed event's end; not before `start`; absent when `all_day` |
| `start_date` | date, nullable | an all-day event's first day; required when `all_day`, absent otherwise |
| `end_date` | date, nullable | an all-day event's last day (inclusive); not before `start_date`; absent when not `all_day` |
| `status` | select, nullable | `confirmed`, `tentative`, `cancelled` |
| `ext` | json, nullable | extension fields, see below |

An event has no default start time. The form asks for a title and the start appropriate to the current `all_day` choice.

An event may be **relative** to the table's base date: `start` / `end` hold `D<n>T<HH:MM>[Z|±HH:MM]`, `start_date` /
`end_date` hold `D<n>` (“Relative dates” below). An event is relative as a whole — both ends relative or both concrete;
relative ends compare by day, then clock — and a repeating event (`rrule`, `recurrence_id`, `occurrences`) starts at a
concrete time.

`ext` keys with a meaning (others are kept):

| key | shape |
| --- | --- |
| `rrule` | an iCalendar RRULE (RFC 5545) of the subset below, e.g. `FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR` |
| `exdate` | ≤ 1000 original starts excluded from the series: datetimes (timed) or dates (all-day), as the event's start is written |
| `recurrence_id` | `{ master: <record_id>, original: <datetime \| date> }`: this record overrides one occurrence of a series (“仅此一次”); never together with `rrule` |
| `tz` | the IANA time zone the series repeats in (`Asia/Shanghai`, `UTC`; ≤ 64 characters, `[A-Za-z0-9_+/-]`) |
| `location` | string ≤ 1024 |
| `color` | `#rrggbb` |
| `busy` | boolean (absent: a timed event is busy, an all-day one free) |
| `reminders` | ≤ 16 of `{ before_min: 0…40320, channel?: string ≤ 64 }`: the service sends a System Notify that long before each occurrence starts (an all-day event: before 09:00 of its first day, in the zone the reminded user chose); `channel` is not read (README “Notices”) |
| `rule_text` | string ≤ 256: a rule the subset cannot express (“每月最后一个法定工作日”), shown as is |
| `occurrences` | ≤ 1000 starts (datetime or date) an Agent wrote for a `rule_text` series |
| `covered_until` | datetime or date: how far `occurrences` (or the reminders an Agent scheduled) reach; the service leaves the reminders of such a record to the Agent |
| `maintenance` | object ≤ 4 KiB: `{ covered_until?, last_success_at?, last_error?, maintainer? }` (D4 §5.4); as `covered_until` for reminders |
| `place` | `{ entity_id, record_id }`: the place (a record of a `buckyos.place@1` table) the event happens at; both ids well formed, the record is not looked up |

### The RRULE subset

Parts separated by `;`, each `NAME=VALUE`, every name at most once, upper case:

- `FREQ` (required): `DAILY` \| `WEEKLY` \| `MONTHLY` \| `YEARLY`
- `INTERVAL`: 1…999
- `COUNT`: 1…1000, or `UNTIL`: `YYYYMMDD` or `YYYYMMDDTHHMMSSZ` — not both
- `BYDAY`: ≤ 7 comma-separated `MO`…`SU`, each with an optional ordinal `-5`…`-1`, `1`…`5` (ordinals only with `MONTHLY` / `YEARLY`)
- `BYMONTHDAY`: ≤ 31 of `1`…`31`, `-1` (`MONTHLY` / `YEARLY` only)
- `BYMONTH`: ≤ 12 of `1`…`12` (`YEARLY` only)
- `BYSETPOS`: one of `-5`…`-1`, `1`…`5`, only with `BYDAY` and `MONTHLY` (“每月最后一个工作日”)
- `WKST`: `MO`…`SU`

Anything else (`BYHOUR`, `BYWEEKNO`, `RDATE`, secondly / minutely / hourly frequencies, lower case) is refused with a
message naming the part: rules outside the subset go to `rule_text` + `occurrences`, never silently simplified.

### Projecting an ordinary schedule table

Calendar control version 4 accepts explicit `plans` and `choices` bindings alongside `events` and `todo`. Each
plan row is displayed from its original table. A row may have a title alone, a date with just a period, or a clock
time. The table may declare the same base date as the calendar and to-do tables. Date changes recompute the view
without changing recorded dates. A choice reserves time only when its group selects that row.

Use `config.plan_fields` to map field roles to column IDs. The default roles are `title`, `date`, `time` (HH:MM),
`period`, `duration_min`, `timezone` (row time zone, falling back to the table’s base zone), `choice` (group record)
and `selected` (the group's single selected record). Calendar projections open the source record for editing.
They do not add event records or register a new standard table.

## Relative dates

A date or datetime field of a table that declares a **base date** (`payload.base_date`, README “Base dates and relative
values”) may hold `D<n>` (a day: `D0` the base date, `D-3` three days before, `n` in −999…999) or `D<n>T<HH:MM>` with an
optional `Z` / `±HH:MM` (a wall clock on that day; without an offset it is the clock of the base date's `tz`, else of
the reader's own zone). The relative form is what is stored: moving the base date rewrites no record, and a reader who
cannot read the base date sees the value as written. A table without a base date refuses relative values, and the
declaration cannot be taken away while records still hold them (`BASE_DATE_IN_USE`: turn them into concrete values in
the same Commit). Field defaults stay concrete.

## `buckyos.place@1`

A place of a trip, a visit or a round, shown by the map control: where it is, which day and in what order.

| field_id | type | rule |
| --- | --- | --- |
| `title` | text, required | the table's `title_field_id` |
| `address` | text, nullable | |
| `lat` | number, nullable | WGS 84 latitude in decimal degrees, −90…90 |
| `lon` | number, nullable | WGS 84 longitude in decimal degrees, −180…180 |
| `category` | select, nullable | initial options `sight`, `food`, `lodging`, `transport`, `shop`, `other` |
| `day` | number, nullable | the trip day it belongs to: a whole number 1…366 |
| `date` | date, nullable | the day's date, when known |
| `order` | text, nullable | an order key (`order_key::check_order_key`): the visiting order within its day |
| `note` | text, nullable | |
| `url` | text, nullable | an `http://` or `https://` link of at most 2048 characters, no whitespace (there is no url type) |
| `ext` | json, nullable | extension fields, kept as they are |

There is no geocoding service. An Agent looks the coordinates up itself and writes `lat` and `lon` together. A person
can paste a latitude and longitude, pick a point on the map or paste a Google Maps place link into the new record form.
A new place needs only its title. A place without coordinates is listed under the map until someone adds its position.

Other records refer to a place minimally, by `ext.place` = `{ entity_id: <place table>, record_id: <place> }`: a
calendar event (checked as above) or a booking in a table of its own.

Optional form settings leave the standard fields unchanged. Each `map-point` editor writes or clears its
latitude and longitude together. A second editor can use a separate pair of numeric fields for an exit.
A default place form may declare `stamp: { field: "stamp_id", directory: { entity_id: "stamps" } }`.
The text field on the place row refers to the selected image in an owner-managed directory marked
`meta.footprint_stamps = true`. Changing this default leaves existing footprints intact.

## `buckyos.footprint@1`

The WebSDK exports `footprintFields(locale, { place, item })` and `standardTableOp("footprint", args)`. Keep every projection column even when its value is optional. Set the title field to `title`.

| Field | Type | Source |
| --- | --- | --- |
| `actor`, `visit_id`, `footprint_id` | text | DID, 32 lowercase hex digits, verified cyfoot ID |
| `added_by` | text | Caller principal, `submitter: true`, `once: false`. Other submitter fields default to one entry. |
| `attribution` | select | `self`, `signed`, `unverified`. The receiver assigns it. |
| `kind` | select | `arrive`, `leave`, `checkin` |
| `occurred_at` | datetime | Absolute UTC instant with millisecond precision |
| `place_name`, `title` | text | Name or address, original title or place name |
| `tz`, `with_names`, `note`, `stamp` | text, optional values | Time zone, ordered companion names joined with 、, note, image ID |
| `attachments` | json, optional value | Ordered array of file IDs |
| `place`, `item` | optional object_ref columns | Local record references to the place and activity tables |

Use `table.put_footprint` with `source_id`, the full `object`, and `expect` set to `absent` or the previous cyfoot ID. Omit local links to preserve them or pass null to remove them. Only the author can correct the object. Custom fields survive corrections. Ordinary cell operations can edit local links and custom fields. An administrator may remove a row. `table.import_footprint` takes the claimed `footprint_id` in place of `expect`. An optional `jwt` must verify with the actor’s trusted Ed25519 key. The store resolves self-contained `did:dev` keys and checks the claims against the same ID. Omit the token to import from a DID whose key is unavailable. Imported unsigned objects are read-only, attributed to their original DID with the importer as submitter, and excluded from inference and statistics.

When `ws.get_info.postcard_version === 1`, a quick check-in can include a `postcard` file ID on
`table.put_footprint`. Upload the finished stamp, the 1200 × 1280 PNG and the optional photo separately.
Keep only the finished stamp in `object.stamp` and the photo in `object.attachments`. The PNG stays outside
cyfoot v1. The commit binds it to this row and cyfoot version in `meta.stamp.{footprint_id,postcard}`.
A local link edit preserves that binding. A new cyfoot version needs its own image or has none. Undo
restores the previous binding. For paired visits with a postcard, both endpoints must have identical
`place` and `item` links, including missing links. An unverified arrival cannot supply a quick departure.

Read the current row first and check `meta.stamp.footprint_id === values.footprint_id`. Request
`asset.stream_url` with `{workspace_id, object_id: meta.stamp.postcard, postcard: {source_id, record_id,
footprint_id, export: false}}` for preview. The response includes `can_export`. The original author
and readers with source `export` can obtain the full PNG. Other readers receive a 600 × 640 preview.
Request a fresh URL with `export: true` to save the original. The service checks the permission,
live row, version and file again when serving the URL. A postcard link grants no generic file read
and cannot populate the offline asset cache. Keep this binding out of redacted copies.

An activity Table Block can bind `footprints`, `stamps` and `photos`. Its `config.item_fields.checkin` action
uses the activity record ID to scope a draft. With `config.item_fields.mine` the timeline filters `actor`
by the viewer’s DID and includes only `self` and `signed` records. The viewer’s principal is the submitter
identity used to find available attachments. Sharing a new photo adds the uploaded object ID to the album
and writes `dir.link` with the local activity and place selectors in the same commit as the footprint.

The record key is the hex SHA-256 of the JCS array `["cyfoot",actor,visit_id,kind]`. Commit validation compares both endpoints in the final state. They must agree on the complete place snapshot and any two local place links. Departure may equal or follow arrival. Either endpoint may stand alone. A check-in occupies the visit alone. Time zones and itinerary schedule changes never shift an instant. The source schema and visible fields determine card eligibility. Use `config.layout = "cards"` with `item_style` set to `footprint.passport` or `footprint.timeline`.


## `buckyos.order@1`

Use an independent source table per authorized set of orders. Create it with
`title_field_id` set to `title` and the six fields returned by WebSDK `orderSourceFields(targetTableId, locale)`.
Only enable binding on a directly connected server reporting `ws.get_info.order_version === 1`.

| field_id | type | rule |
| --- | --- | --- |
| `title` | text, required | Name of the first order item |
| `identity` | text, required | Merchant order key from `ndn.recordKey(ndn.OBJ_TYPE_ORDER, order)` |
| `object_id` | text, required | Verified `cyorder` content identifier |
| `object` | text, required | Canonical JSON of the complete order, up to 65,536 UTF-8 bytes |
| `previous` | text, nullable | Prior `object_id` for this identity, omitted for the first version |
| `target` | object_ref, required | Live `table_record` selector, `ref_purpose` set to `record`, `ref_table` set to another table |

Use `orderToSourceRecord` to preview a validated version against the complete history of its target.
Skip a duplicate. Confirm any shared title or total with the user and commit those fields together with
`table.insert_records` on the source. Preserve the target record id. Recheck the saved projection using
`readOrderSource`. Order rows are immutable. Undo is subject to the version chain checks. Deleting a target
leaves its order history and files in place.

Both `doc.prepare` and `doc.commit` check source read and insert rights, target update rights, the
`OrderObject::from_json_value_checked` result, projection and version chain. A source allows one target per
merchant order and one order per target. A known old version or stale predecessor is refused. The CYFS
object has no merchant revision counter, so review the differences for every previously unseen version.

The owner and readers granted access directly on the source can read its orders. A `buckyos.dir` created with
`payload.meta.private` set to `true` uses the same rule with independent grants. That flag is fixed at creation.
Upload or authorize every referenced `cyfile` before binding. The order retains the child files while access
to file bytes follows the readable directory or other independent file reference. An order reference alone
does not grant a download. Share exports, offline replicas, presentation copies, Wishes, publications and
Agents omit private content. An owner's personal backup can retain both orders and documents.

For live updates, set `filter.detail` to `touched` or enable `filter.notify_private` in a regular
`doc.get_changes` request. Each commit reports at most one notification per readable private entity. Only
`entity_id`, `change` and `rev` are included in the notification. Refetch using current permissions. A regular
request omits these notifications by default. The operations and row deltas always exclude private content.
