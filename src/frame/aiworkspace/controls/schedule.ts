/* The official data controls (控件机制 TODO §0.1, §0.2, G13): the to-do list / board and the calendar. They show the
 * records of standard tables (`buckyos.todo@1`, `buckyos.calendar@1`; schemas/standard-tables.md) as projected Blocks
 * — nothing about an item is stored in the control. What every reader shares: their catalogue entries and the
 * self-descriptions an Agent reads; the Desktop's ContainerDefinitions add the canvas behaviour. */

import type { ControlDescriptor } from './catalog.ts'
import type { Template } from './projection.ts'

const TODO_AGENT = `# todo — the to-do control (list and board)

A \`buckyos.container\` with \`kind: "todo"\` on a canvas. It shows one to-do table (a \`buckyos.table-source\` with
\`schema_id: "buckyos.todo@1"\`) bound as \`bindings.items\`. **The items are the table's records**: to add, complete,
move or rename a to-do, write the table (\`table.insert_records\` / \`table.set_values\`), never Blocks — the control
shows the change at once. Nothing is stored per item in the control.

## The table (fields by id)

| field | type | meaning |
| --- | --- | --- |
| \`title\` | text, required | the to-do |
| \`status\` | select, required | omitting this field on insert takes its schema default (initially \`todo\`); a column of the board, in option order (default options \`todo\`, \`doing\`, \`done\`). **Closed** are \`done\` (completed) and \`skipped\` (not applicable; a table has it only when someone added the option): no reminders, never overdue. Every other status — the ones people add too — is open |
| \`due\` | date | due date: \`YYYY-MM-DD\`, or \`D<n>\` on a table with a base date (below) |
| \`order\` | text | an order key (base-36 fractional index, as \`order_key\`): list and column order, among siblings for subtasks |
| \`done_at\` | datetime | when it was completed |
| \`parent\` | record reference to this table, optional | the item it is a subtask of (absent: top level) |
| \`assignee\` | person (several), optional | the principal ids of the people it is assigned to |
| \`ext\` | json object | \`priority\` (low / normal / high / urgent), \`tags\` (strings), \`reminders\`; \`assignee\` only on a table without the field |

A record's body (\`table.set_body\`, a rich text under the table) holds its notes.

**Subtasks.** The table declares \`tree: { "parent_field": "parent", "order_field": "order" }\` (a key of its payload) and
a subtask's \`parent\` is \`{ "entity_id": <the table>, "version": { "mode": "live_head" }, "selector": { "kind": "table_record", "record_id": <parent> } }\`
(a bare record id is taken too). A cycle is refused (\`TREE_CYCLE\`), so is a 33rd level. A table made before
subtasks lacks both: \`table.add_field\` the \`parent\` field (\`type: "object_ref", ref_purpose: "record", ref_table: <the table>\`)
and \`entity.set_keys\` the \`tree\` key (\`buckyos aiws table field-add … --record-of .\`, \`buckyos aiws table tree\`).
A parent and its subtasks do not follow each other: completing one changes nothing else. Deleting a parent does not
delete its subtasks (they become top-level items): delete them in the same \`table.delete_records\` when they should go.
\`doc.query\` reads a subtree with \`WITH RECURSIVE\`; the \`parent\` column is the parent's record id.

**Relative due dates.** A table with \`base_date\` (\`{ "date": "2027-03-24" | null, "name"?, "tz"? }\`, or \`{ "ref": … }\` to a
date cell kept elsewhere) takes \`D<n>\` in \`due\`: \`D0\` is the base date, \`D-3\` three days before, \`D2\` two days
after. The value stays as written; every reader computes the day from the base date, so changing the base date moves
them all and rewrites no record. While the base date is not decided a relative due date has no day: not overdue, no
reminder. SQL gives the computed day in \`due\` (NULL when unknown) and the text as written in \`"due@rel"\`.

**How a status looks.** The status option's \`icon\` (\`circle\`, \`half\`, \`check\`, \`dash\`, \`star\`, \`flag\`, \`clock\`,
\`pause\`, \`question\`, \`bed\`, \`plane\`, \`ticket\`, \`utensils\`, or \`{ "entity_id": <an image> }\`) and \`color\` (\`#rrggbb\`, or \`accent\` / \`green\` / \`amber\` /
\`red\` / \`blue\` / \`purple\` / \`gray\`) — \`table.add_option\` / \`table.update_option\` — are drawn where the check box is,
in every view of the table. Whether a status's title is \`plain\`, \`dim\` or \`strike\` is this control's
\`config.status_style\` (\`{ <option id>: … }\`).

## The control

\`payload: { kind: "todo", layout: { mode: "data" }, title?, bindings: { items: { entity_id: <table> } }, config? }\` with a
numeric \`placement { x, y, w, h }\` (it holds no Blocks). \`config\` is the default view: \`mode\` (\`list\` | \`board\`),
\`hide_done\` (boolean), \`collapsed\` (status option ids of folded columns), \`folded\` (record ids of parents whose
subtasks are not listed), and \`status_style\`. Each person's own view is their user state. The list shows subtasks
indented under their parent; on the board a subtask is a card of its own with its parent's title.

Set \`config.fit_content\` to \`true\` for a list that scrolls with its flow page. Scope the list with a \`table_query\`
selector on \`bindings.items\`. Quick add and paste can set extra fields from \`config.create_defaults\`, keyed by
field id. The control manages \`title\`, \`status\`, \`done_at\`, \`parent\` and \`order\`. To link a task to an entry in
another table, add a record reference field for that table. The list links to the first such reference with a value.

## Place one

\`buckyos aiws place todo --workspace <ws> --surface <canvas> [--bind "items=<table>"]\` runs the control's on_bind the
way a person's insertion does: no to-do table in the workspace → one is created on the canvas (owned by the control),
exactly one → it is shown, several → give \`--bind\` (the command fails with \`NEEDS_UI\` naming the binding). It answers the
control's id and the table it shows; add items with \`table.insert_records\` or \`xcall owner.todo\` (for the schedule).

## By hand (doc.commit)

Only when the command is not at hand: create the table and the control in one Commit.

\`\`\`json
{ "op": "entity.create", "entity_id": "todo1", "type_id": "buckyos.table-source", "schema_id": "buckyos.todo@1", "parent_id": "<content folder>",
  "order_key": "a", "payload": { "title_field_id": "title", "fields": [
    { "field_id": "title", "name": "Title", "type": "text", "required": true },
    { "field_id": "status", "name": "Status", "type": "select", "required": true, "default": "todo", "options": [{ "option_id": "todo", "label": "To do" }, { "option_id": "doing", "label": "In progress" }, { "option_id": "done", "label": "Done" }] },
    { "field_id": "due", "name": "Due", "type": "date", "nullable": true }, { "field_id": "order", "name": "Order", "type": "text", "nullable": true },
    { "field_id": "done_at", "name": "Completed", "type": "datetime", "nullable": true }, { "field_id": "ext", "name": "Extension", "type": "json", "nullable": true }] } }
{ "op": "entity.create", "entity_id": "todoctl1", "type_id": "buckyos.container", "parent_id": "<surface>", "order_key": "b",
  "placement": { "x": 40, "y": 40, "w": 420, "h": 560 }, "payload": { "kind": "todo", "layout": { "mode": "data" }, "bindings": { "items": { "entity_id": "todo1" } } } }
{ "op": "table.insert_records", "source_id": "todo1", "records": [{ "record_id": "t1", "values": { "title": "Buy milk", "order": "i" } }] }
\`\`\`

The placement is numbers (never \`"auto"\`): a data control is sized like a Block.

## The private schedule

Use \`xcall owner.todo list\` or \`xcall owner.todo add title="Buy milk"\` for the signed-in person's to-dos. The
default provider looks up the workspace named \`schedule\` and creates the standard tables on the first authorized
write. Pass a returned \`record_ref\` to edit an item and give the person its \`open_url\`.
`

const CALENDAR_AGENT = `# calendar — the calendar control

A \`buckyos.container\` with \`kind: "calendar"\`. It shows the calendar tables (\`schema_id: "buckyos.calendar@1"\`) listed
in \`bindings.events\` and the due dates of the to-do tables (\`buckyos.todo@1\`, read only) listed in \`bindings.todo\`:
both bindings are lists, \`[{ "entity_id": … }, …]\`. **Events are the table's records**: write the table, never Blocks.

## The table (fields by id)

| field | type | meaning |
| --- | --- | --- |
| \`title\` | text, required | |
| \`all_day\` | boolean | an all-day event (absent: timed) |
| \`start\` / \`end\` | datetime (RFC 3339) | a timed event requires \`start\`; \`end\` cannot precede it. On a table with a base date also \`D<n>T<HH:MM>\`, optionally with \`Z\` or \`±HH:MM\` |
| \`start_date\` / \`end_date\` | date | an all-day event requires \`start_date\`; \`end_date\` is inclusive. On a table with a base date also \`D<n>\` |
| \`status\` | select | confirmed / tentative / cancelled |
| \`ext\` | json object | \`rrule\` (iCalendar RRULE subset), \`exdate\` (excluded original starts), \`recurrence_id\` \`{ master, original }\` (overrides one occurrence), \`tz\` (IANA zone the series repeats in), \`location\`, \`color\`, \`reminders\`, \`rule_text\` + \`occurrences\` + \`covered_until\` (rules outside the subset, occurrences an Agent wrote), \`maintenance\` |

Repeating: \`FREQ=DAILY|WEEKLY|MONTHLY|YEARLY\`, \`INTERVAL\`, \`COUNT\` or \`UNTIL\`, \`BYDAY\` (ordinals with monthly /
yearly: \`-1FR\` = last Friday), \`BYMONTHDAY\`, \`BYMONTH\`, \`BYSETPOS\`, \`WKST\`. Every weekday:
\`FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR\`. An occurrence's id is \`<record_id>@<original start>\`. "Only this one" writes an
override record; "skip today" adds the original to \`ext.exdate\`.

**Relative events.** A calendar table with \`base_date\` (a key of its payload: \`{ "date": "2027-03-24" | null, "name"?, "tz"? }\`,
or \`{ "ref": … }\` to a date cell kept elsewhere) takes days counted from it: an all-day event from \`D3\` to \`D5\`, a
timed one from \`D0T22:30+09:00\` to \`D1T06:10+08:00\` (each end with its own offset; without one the clock is the base
date's \`tz\`, and without that every reader's own). Both ends are relative or both concrete; a repeating event starts
at a concrete value. The values stay as written: the calendar places them from the base date, so changing it moves
them all. While the base date is not decided they are listed apart ("waiting for the date"), by day and clock. The
due dates of to-do tables are placed the same way; dragging one to another day writes its \`due\` (\`D-3\` a day later
is \`D-2\`).

## The control

\`payload: { kind: "calendar", layout: { mode: "data" }, title?, bindings: { events: [{ entity_id }, …], todo?: [{ entity_id }, …], plans?: [{ entity_id }, …], choices?: [{ entity_id }, …] }, config? }\`
with a numeric placement. \`config\`: \`view\` (\`day\` | \`week\` | \`month\` | \`agenda\`), \`week_start\` (0 Monday … 6 Sunday),
\`day_start\` (first hour shown), \`colors\` (\`{ <table entity id>: "#rrggbb" }\`; otherwise each table gets the next colour).

Use an explicit \`plans\` binding to show table rows without writing events; press one to edit the original record.
\`config.plan_fields\` maps roles to field ids (defaults: title, date, time, period, duration_min, timezone,
choice, selected). A date can be D<n> against the table's base date, or a calendar date. Time is HH:MM in the row's
zone or the table's zone. A period without a clock is listed for that day; no date goes in Unscheduled. Bind
\`choices\` to include only the selected row of each group. An unbound or undecided group reserves no time.

## Place one

\`buckyos aiws place calendar --workspace <ws> --surface <canvas> [--bind "events=<table>;todo=<t1>,<t2>"]\` runs the
control's on_bind: no calendar table → one is created on the canvas, one → shown, several → give \`--bind\`; every to-do
table of the workspace is added to \`todo\` unless you give the list.

## By hand (doc.commit)

Only when the command is not at hand: create the table and the control in one Commit.

\`\`\`json
{ "op": "entity.create", "entity_id": "calctl1", "type_id": "buckyos.container", "parent_id": "<surface>", "order_key": "c",
  "placement": { "x": 40, "y": 40, "w": 880, "h": 640 }, "payload": { "kind": "calendar", "layout": { "mode": "data" }, "bindings": { "events": [{ "entity_id": "<calendar table>" }] }, "config": { "view": "week" } } }
{ "op": "table.insert_records", "source_id": "<calendar table>", "records": [
  { "record_id": "e1", "values": { "title": "Stand-up", "start": "2026-11-16T01:00:00Z", "end": "2026-11-16T01:15:00Z", "ext": { "rrule": "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR", "tz": "Asia/Shanghai" } } },
  { "record_id": "e2", "values": { "title": "Trip", "all_day": true, "start_date": "2026-11-20", "end_date": "2026-11-22" } }] }
\`\`\`

The placement is numbers (never \`"auto"\`): a data control is sized like a Block.

Use \`xcall owner.cal list\` with an offset-bearing \`from\` and \`to\` for the person's calendar. Use
\`xcall owner.cal add\` to create an event. Keep its \`record_ref\` for changes and open its \`open_url\` from the desktop.
`

export const TODO_CONTROL: ControlDescriptor = {
  kind: 'todo',
  title: 'To-do',
  summary: 'A to-do list that is also a board: the records of a to-do table, ticked, reordered and moved between status columns.',
  when: 'To show and work through a to-do table (buckyos.todo@1) on a canvas: a checklist, a task board.',
  formats: [],
  agent: TODO_AGENT,
}

export const CALENDAR_CONTROL: ControlDescriptor = {
  kind: 'calendar',
  title: 'Calendar',
  summary: 'A day / week / month / agenda calendar of the events in calendar tables, repeating events included.',
  when: 'To show and edit events of a calendar table (buckyos.calendar@1) on a canvas: meetings, plans, a team calendar.',
  formats: [],
  agent: CALENDAR_AGENT,
}

// ---- the templates their items are projected with (label, shape; Q1) — part of their public contracts (contracts.ts)

const RING = '<circle cx="10" cy="10" r="8.5" style="fill:none;stroke:var(--aiws-shape-stroke);stroke-width:1.5"/>'
const LINE = 'fill:none;stroke:var(--aiws-shape-stroke);stroke-linecap:round;stroke-linejoin:round'
const SOLID = 'fill:var(--aiws-shape-stroke);stroke:var(--aiws-shape-stroke);stroke-width:1;stroke-linejoin:round'

/** The built-in icons of a status (an option's `icon`; 待办与日历 TODO T2), drawn in the status colour where the check
 * box is. The names are the websdk's `STATUS_ICONS`. */
export const STATUS_ICON_SVG: Record<string, { viewBox: string; body: string }> = {
  bed: { viewBox: '0 0 20 20', body: `<path d="M2 4v12M18 16v-6a3 3 0 0 0-3-3H9v6m-7 0h16" style="${LINE};stroke-width:1.5"/><circle cx="5.5" cy="9" r="1.7" style="${SOLID}"/>` },
  plane: { viewBox: '0 0 20 20', body: `<path d="m3 17 1.5-3-2-2 1-1 3.8.9L10 9 3 5l1.5-1.5 9 1.5 2-2c2.2-2.2 4-1 1.5 1.5l-2 2 1.5 9L15 17l-4-7-2.9 2.7.9 3.8-1 1-2-2z" style="${LINE};stroke-width:1.3"/>` },
  ticket: { viewBox: '0 0 20 20', body: `<path d="M2 4h16v4a2 2 0 0 0 0 4v4H2v-4a2 2 0 0 0 0-4zm10 0v2m0 3v2m0 3v2" style="${LINE};stroke-width:1.5"/>` },
  utensils: { viewBox: '0 0 20 20', body: `<path d="M3 2v5q3 5 6 0V2M6 2v16m10 0V2q-4 3-4 9h4" style="${LINE};stroke-width:1.5"/>` },
  circle: { viewBox: '0 0 20 20', body: RING },
  half: { viewBox: '0 0 20 20', body: `${RING}<path d="M10 3.6a6.4 6.4 0 0 0 0 12.8z" style="fill:var(--aiws-shape-stroke);stroke:none"/>` },
  check: { viewBox: '0 0 20 20', body: '<circle cx="10" cy="10" r="9.25" style="fill:var(--aiws-shape-stroke);stroke:none"/><path d="M6 10.4l2.6 2.6L14 7.6" style="fill:none;stroke:#ffffff;stroke-width:2;stroke-linecap:round;stroke-linejoin:round"/>' },
  dash: { viewBox: '0 0 20 20', body: `${RING}<path d="M6.5 10h7" style="${LINE};stroke-width:1.8"/>` },
  star: { viewBox: '0 0 20 20', body: `<path d="M10 2.3l2.3 4.85 5.3.7-3.85 3.7.95 5.25L10 14.3l-4.7 2.5.95-5.25L2.4 7.85l5.3-.7z" style="${SOLID}"/>` },
  flag: { viewBox: '0 0 20 20', body: `<path d="M5 17.5v-15" style="${LINE};stroke-width:1.6"/><path d="M5 3.5h10l-2.4 3.25L15 10H5z" style="${SOLID}"/>` },
  clock: { viewBox: '0 0 20 20', body: `${RING}<path d="M10 5.8V10l2.8 1.8" style="${LINE};stroke-width:1.6"/>` },
  pause: { viewBox: '0 0 20 20', body: `${RING}<path d="M8 7v6M12 7v6" style="${LINE};stroke-width:1.8"/>` },
  question: { viewBox: '0 0 20 20', body: `${RING}<path d="M7.9 7.9a2.2 2.2 0 1 1 3.3 1.9c-.7.4-1.2.9-1.2 1.7" style="${LINE};stroke-width:1.6"/><circle cx="10" cy="14.2" r=".95" style="fill:var(--aiws-shape-stroke);stroke:none"/>` },
}

/** The arrow of a parent's row: unfolded (down) and folded (right). */
export const FOLD_SVG = {
  open: { viewBox: '0 0 20 20', body: `<path d="M5.5 8l4.5 4.5L14.5 8" style="${LINE};stroke-width:1.7"/>` },
  folded: { viewBox: '0 0 20 20', body: `<path d="M8 5.5l4.5 4.5L8 14.5" style="${LINE};stroke-width:1.7"/>` },
}

/** What the to-do templates read of an item (the host fills it from the record, the status option and the control's
 * `config.status_style`): part of the to-do control's contract. */
export const TODO_ITEM_SCOPE: Record<string, string> = {
  title: 'the title', due: 'the due date as stored (YYYY-MM-DD, or D<n> relative to the table\'s base date)', status: 'the status option id', status_label: 'its label',
  status_icon: 'the built-in icon of the status (its option\'s icon, else the default of the status); absent when the icon is an image',
  status_svg: 'that icon drawn (STATUS_ICON_SVG)', status_image: '{ object_id, media_type } when the option\'s icon is an image of the Workspace',
  status_color: 'the colour of the icon and the status label (the option\'s colour, else accent for a check, muted otherwise)',
  title_style: 'plain | dim | strike — config.status_style of the status, else its default', title_color: 'text, or muted for a dimmed or struck title', title_strike: 'true for strike',
  status_shown: 'the status label is drawn (not for the first status and not for done)', due_format: 'relative_day for a relative due date, else relative (to today)',
  base: 'the table\'s base date { date, tz? } as the reader has it (a relative due date computes from it)', due_short: 'a narrow place (a phone): a relative due date shows only the day it computes to, or D<n> while the base date is unknown', due_color: 'danger when the computed due date has passed and the item is open, accent on its day, else muted',
  parent_title: 'the title of its parent item (board cards)', has_children: 'it has subtasks', fold_svg: 'the fold arrow (FOLD_SVG.open | folded)',
  assignee: 'the principal ids of the people it is assigned to', priority_color: 'the colour of ext.priority', tags: 'ext.tags joined', noted: 'it has an annotation',
  'title_r, status_r, who_r, who_w, due_w, title_y, check_y, tags_r': 'where the host puts the right-hand nodes (they depend on what the row shows)',
  'row_fill, row_stroke, card_stroke': 'the selection look',
}

/** A list row: background, the fold arrow of a parent, the status icon where the check box is, title (edited in
 * place), status, the people it is assigned to, due date. A subtask's row starts further right (the host indents the
 * row's box by its depth; the fold arrow sits before it). */
export const LIST_TEMPLATE: Template = {
  nodes: [
    { id: 'bg', view: 'shape', role: 'body', config: { shape: 'rect', radius: 6, fill: '{{item.row_fill}}', stroke: '{{item.row_stroke}}', stroke_width: 1 } },
    { id: 'fold', view: 'shape', role: 'fold', when: '{{item.has_children}}', box: { x: -18, y: 10, w: 18, h: 18 }, config: { shape: 'svg', svg: '{{item.fold_svg}}', fill: 'none', stroke: 'muted' } },
    { id: 'check', view: 'shape', role: 'check', when: '{{item.status_svg}}', box: { x: 8, y: 9, w: 20, h: 20 }, config: { shape: 'svg', svg: '{{item.status_svg}}', fill: 'none', stroke: '{{item.status_color}}' } },
    { id: 'check_img', view: 'asset', role: 'check', when: '{{item.status_image}}', box: { x: 8, y: 9, w: 20, h: 20 }, config: { object_id: '{{item.status_image.object_id}}', media_type: '{{item.status_image.media_type}}', fit: 'contain' } },
    { id: 'prio', view: 'shape', role: 'body', when: '{{item.priority_color}}', box: { x: 34, y: 15, w: 4, h: 8 }, config: { shape: 'rect', radius: 2, fill: '{{item.priority_color}}', stroke: 'none' } },
    { id: 'title', view: 'label', role: 'title', edit: 'title', box: { x: 42, r: '{{item.title_r}}' }, config: { value: '{{item.title}}', font_size: 14, font_color: '{{item.title_color}}', strike: '{{item.title_strike}}' } },
    { id: 'status', view: 'label', role: 'status', when: '{{item.status_shown}}', box: { w: 72, r: '{{item.status_r}}' }, config: { value: '{{item.status_label}}', font_size: 11, font_color: '{{item.status_color}}', align: 'right' } },
    { id: 'who', view: 'person', role: 'assignee', when: '{{item.assignee}}', box: { w: '{{item.who_w}}', r: '{{item.who_r}}', y: 8, h: 22 }, config: { people: '{{item.assignee}}', max: 3, size: 22 } },
    { id: 'due', view: 'label', role: 'body', box: { w: '{{item.due_w}}', r: 8 }, config: { value: '{{item.due}}', format: '{{item.due_format}}', base: '{{item.base}}', short: '{{item.due_short}}', font_size: 12, font_color: '{{item.due_color}}', align: 'right' } },
    { id: 'note', view: 'shape', role: 'body', when: '{{item.noted}}', box: { x: 26, y: 8, w: 7, h: 7 }, config: { shape: 'ellipse', fill: 'warning', stroke: 'surface', stroke_width: 1.5 } },
  ],
}

/** A board card: background, the parent's title (a subtask), title (wrapping), the status icon, due date, priority
 * bar, tags, the people it is assigned to. */
export const CARD_TEMPLATE: Template = {
  nodes: [
    { id: 'bg', view: 'shape', role: 'body', config: { shape: 'rect', radius: 8, fill: 'surface', stroke: '{{item.card_stroke}}', stroke_width: 1 } },
    { id: 'prio', view: 'shape', role: 'body', when: '{{item.priority_color}}', box: { x: 0, y: 8, w: 3, b: 8 }, config: { shape: 'rect', radius: 1.5, fill: '{{item.priority_color}}', stroke: 'none' } },
    { id: 'parent', view: 'label', role: 'body', when: '{{item.parent_title}}', box: { x: 36, y: 7, r: 10, h: 14 }, config: { value: '{{item.parent_title}}', font_size: 11, font_color: 'muted' } },
    { id: 'check', view: 'shape', role: 'check', when: '{{item.status_svg}}', box: { x: 10, y: '{{item.check_y}}', w: 18, h: 18 }, config: { shape: 'svg', svg: '{{item.status_svg}}', fill: 'none', stroke: '{{item.status_color}}' } },
    { id: 'check_img', view: 'asset', role: 'check', when: '{{item.status_image}}', box: { x: 10, y: '{{item.check_y}}', w: 18, h: 18 }, config: { object_id: '{{item.status_image.object_id}}', media_type: '{{item.status_image.media_type}}', fit: 'contain' } },
    { id: 'title', view: 'label', role: 'title', edit: 'title', box: { x: 36, y: '{{item.title_y}}', r: 10, b: 6 }, config: { value: '{{item.title}}', font_size: 13, font_color: '{{item.title_color}}', strike: '{{item.title_strike}}', wrap: true, valign: 'top' } },
    { id: 'due', view: 'label', role: 'body', when: '{{item.due}}', box: { x: 36, h: 18, b: 6, w: 130 }, config: { value: '{{item.due}}', format: '{{item.due_format}}', base: '{{item.base}}', short: '{{item.due_short}}', font_size: 11, font_color: '{{item.due_color}}' } },
    { id: 'tags', view: 'label', role: 'body', when: '{{item.tags}}', box: { r: '{{item.tags_r}}', h: 18, b: 6, w: 100 }, config: { value: '{{item.tags}}', font_size: 11, font_color: 'muted', align: 'right' } },
    { id: 'who', view: 'person', role: 'assignee', when: '{{item.assignee}}', box: { r: 8, b: 5, w: '{{item.who_w}}', h: 20 }, config: { people: '{{item.assignee}}', max: 3, size: 20 } },
    { id: 'note', view: 'shape', role: 'body', when: '{{item.noted}}', box: { r: 6, y: 6, w: 7, h: 7 }, config: { shape: 'ellipse', fill: 'warning', stroke: 'none' } },
  ],
}

/** A bar of the month grid / the all-day row: a filled strip with the title (a timed one starts with its time). One
 * placed by a relative value carries the day as a small tag before the title (`rel`: `D-3`). A due to-do is a pale strip
 * with its status icon and the people it is assigned to. */
export const BAR_TEMPLATE: Template = {
  nodes: [
    { id: 'bg', view: 'shape', role: 'body', config: { shape: 'rect', radius: 4, fill: '{{item.fill}}', stroke: '{{item.stroke}}', stroke_width: 1, opacity: '{{item.opacity}}' } },
    { id: 'dot', view: 'shape', role: 'body', when: '{{item.dot}}', box: { x: 5, y: 6, w: 7, h: 7 }, config: { shape: 'ellipse', fill: '{{item.color}}', stroke: 'none' } },
    { id: 'icon', view: 'shape', role: 'body', when: '{{item.status_svg}}', box: { x: 3, y: 3, w: 13, h: 13 }, config: { shape: 'svg', svg: '{{item.status_svg}}', fill: 'none', stroke: '{{item.status_color}}' } },
    { id: 'icon_img', view: 'asset', role: 'body', when: '{{item.status_image}}', box: { x: 3, y: 3, w: 13, h: 13 }, config: { object_id: '{{item.status_image.object_id}}', media_type: '{{item.status_image.media_type}}', fit: 'contain' } },
    { id: 'rel', view: 'label', role: 'body', when: '{{item.rel}}', box: { x: '{{item.rel_x}}', y: 3, w: '{{item.rel_w}}', h: 14 }, config: { value: '{{item.rel}}', font_size: 10, font_color: '{{item.rel_ink}}', background_color: '{{item.rel_fill}}', weight: 'medium', align: 'center' } },
    { id: 'title', view: 'label', role: 'body', box: { x: '{{item.pad}}', r: '{{item.title_r}}' }, config: { value: '{{item.text}}', font_size: 12, font_color: '{{item.ink}}', weight: 'medium', strike: '{{item.cancelled}}' } },
    { id: 'who', view: 'person', role: 'body', when: '{{item.assignee}}', box: { r: 3, y: 2, w: '{{item.who_w}}', h: 16 }, config: { people: '{{item.assignee}}', max: 3, size: 16 } },
  ],
}

/** A timed event in the time grid: a block with the title (after the `D<n>` tag of a relative one) and its time; its
 * bottom edge resizes it. */
export const BLOCK_TEMPLATE: Template = {
  nodes: [
    { id: 'bg', view: 'shape', role: 'body', config: { shape: 'rect', radius: 6, fill: '{{item.fill}}', stroke: '{{item.stroke}}', stroke_width: 1, opacity: '{{item.opacity}}' } },
    { id: 'edge', view: 'shape', role: 'body', box: { x: 0, y: 3, w: 3, b: 3 }, config: { shape: 'rect', radius: 1.5, fill: '{{item.color}}', stroke: 'none' } },
    { id: 'rel', view: 'label', role: 'body', when: '{{item.rel}}', box: { x: 8, y: 3, w: '{{item.rel_w}}', h: 14 }, config: { value: '{{item.rel}}', font_size: 10, font_color: '{{item.rel_ink}}', background_color: '{{item.rel_fill}}', weight: 'medium', align: 'center' } },
    { id: 'title', view: 'label', role: 'body', box: { x: '{{item.title_x}}', y: 2, r: 4, h: '{{item.title_h}}' }, config: { value: '{{item.title}}', font_size: 12, font_color: '{{item.ink}}', weight: 'medium', wrap: '{{item.wrap}}', valign: 'top', strike: '{{item.cancelled}}' } },
    { id: 'time', view: 'label', role: 'body', when: '{{item.show_time}}', box: { x: 8, y: '{{item.time_y}}', r: 4, h: 16 }, config: { value: '{{item.time}}', font_size: 11, font_color: '{{item.ink2}}' } },
    { id: 'resize', view: 'shape', role: 'resize-end', when: '{{item.resizable}}', box: { x: 0, b: 0, r: 0, h: 6 }, config: { shape: 'rect', fill: 'none', stroke: 'none' } },
  ],
}

/** An agenda row: the time, a colour dot (a due to-do: its status icon), the `D<n>` tag of a relative item and the
 * title, then the people a to-do is assigned to. The rows of the "waiting for the date" list are these too: their time
 * column holds the day and clock as written. */
export const AGENDA_TEMPLATE: Template = {
  nodes: [
    { id: 'bg', view: 'shape', role: 'body', config: { shape: 'rect', radius: 6, fill: '{{item.row_fill}}', stroke: 'none' } },
    { id: 'time', view: 'label', role: 'body', box: { x: 8, w: 96 }, config: { value: '{{item.time}}', font_size: 12, font_color: 'muted' } },
    { id: 'dot', view: 'shape', role: 'body', when: '!{{item.todo}}', box: { x: 108, y: '50%', w: 9, h: 9 }, config: { shape: 'ellipse', fill: '{{item.color}}', stroke: 'none' } },
    { id: 'icon', view: 'shape', role: 'body', when: '{{item.status_svg}}', box: { x: 104, y: '{{item.icon_y}}', w: 16, h: 16 }, config: { shape: 'svg', svg: '{{item.status_svg}}', fill: 'none', stroke: '{{item.status_color}}' } },
    { id: 'icon_img', view: 'asset', role: 'body', when: '{{item.status_image}}', box: { x: 104, y: '{{item.icon_y}}', w: 16, h: 16 }, config: { object_id: '{{item.status_image.object_id}}', media_type: '{{item.status_image.media_type}}', fit: 'contain' } },
    { id: 'rel', view: 'label', role: 'body', when: '{{item.rel}}', box: { x: 126, y: '{{item.rel_y}}', w: '{{item.rel_w}}', h: 16 }, config: { value: '{{item.rel}}', font_size: 11, font_color: '{{item.rel_ink}}', background_color: '{{item.rel_fill}}', weight: 'medium', align: 'center' } },
    { id: 'title', view: 'label', role: 'body', box: { x: '{{item.title_x}}', r: '{{item.title_r}}' }, config: { value: '{{item.title}}', font_size: 14, font_color: '{{item.title_ink}}', strike: '{{item.cancelled}}' } },
    { id: 'who', view: 'person', role: 'body', when: '{{item.assignee}}', box: { r: 8, y: '{{item.who_y}}', w: '{{item.who_w}}', h: 20 }, config: { people: '{{item.assignee}}', max: 3, size: 20 } },
  ],
}
