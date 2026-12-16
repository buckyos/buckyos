/* The public contracts of the official data controls (控件机制 TODO G13): the to-do control, the calendar and the map declared in
 * the shape of an extension's `component.json` — identity, version, properties (the instance's defaults; which of them
 * each person keeps for themself, G6), bindings (standard tables), the templates items are projected with, the
 * layouts, what a press or a drag on a template's role writes, the menu actions and the self-description an Agent
 * reads. Generated into `aiws/contracts/<kind>.json` (tools/build_catalog.ts), returned by `control.describe`. What a
 * composite extension can declare of the same mechanisms is composition.json's manifest 4 (`projections`, events from
 * a projection's role, `media`, a slot's `visible`); the board's columns, the time grid and pop-overs stay the host's. */

import { CALENDAR_CONTROL, AGENDA_TEMPLATE, BAR_TEMPLATE, BLOCK_TEMPLATE, CARD_TEMPLATE, FOLD_SVG, LIST_TEMPLATE, STATUS_ICON_SVG, TODO_CONTROL, TODO_ITEM_SCOPE } from './schedule.ts'
import { ITEM_FIELDS_SCHEMA, MAP_STOP_FIELDS_SCHEMA, STOP_FIELDS_SCHEMA } from './stops.ts'
import { MAP_PLACE_DETAIL_SCHEMA } from './placeDetail.ts'
import { MAP_CONTROL, MAP_PHONE_PROPERTIES, MAP_ROUTES_SCHEMA, OSM_ATTRIBUTION, OSM_TILE_URL, PIN_TEMPLATE, PLACE_CATEGORIES, PLACE_SCHEMA_ID, TRAVEL_MODES } from './map.ts'
import { PARAMS_CONTROL } from './params.ts'

/** Raised when a contract changes in a way a reader must know (a template's roles, a gesture's write, a property, what a
 * binding name means). */
export const CONTRACT_VERSION = { todo: 3, calendar: 4, map: 9, params: 1 }
const AUTHOR = 'did:bns:buckyos'

export function todoContract(): Record<string, unknown> {
  return {
    manifest_version: 4,
    ident: { author_did: AUTHOR, name: 'todo' },
    kind: 'builtin',
    version: CONTRACT_VERSION.todo,
    title: 'To-dos',
    description: TODO_CONTROL.summary,
    default_size: { w: 420, h: 520 },
    config_schema: {
      type: 'object',
      properties: {
        mode: { enum: ['list', 'board'], default: 'list', title: 'View' },
        hide_done: { type: 'boolean', default: false, title: 'Hide completed' },
        collapsed: { type: 'array', items: { type: 'string' }, title: 'Folded columns (status options)' },
        folded: { type: 'array', maxItems: 2000, items: { type: 'string' }, title: 'Folded parent items (record ids): their subtasks are not listed' },
        mine: { type: 'boolean', default: false, title: 'Only the items assigned to the reader (their parents stay, dimmed)' },
        create_defaults: { type: 'object', title: 'Field values for quick add and paste, by field id' },
        fit_content: { type: 'boolean', default: false, title: 'Let the list scroll with its flow page' },
        status_style: {
          type: 'object', title: 'How the title of an item in a status is written, by status option id (absent: done is struck, skipped is dimmed, the others plain)',
          additionalProperties: { enum: ['plain', 'dim', 'strike'] },
        },
      },
    },
    /** The properties each person keeps as their own (user state `block:<id>/view`); the instance's are the default. */
    user_state: ['mode', 'hide_done', 'collapsed', 'folded', 'mine'],
    bindings: {
      items: {
        accepts: ['buckyos.table-source'], schema_id: 'buckyos.todo@1', required: true, title: 'To-do table', owned: 'created with the control',
        optional_fields: { parent: 'subtasks: a record reference to the table itself, declared as the table\'s tree { parent_field: "parent", order_field: "order" }', assignee: 'the people an item is assigned to (person, several)' },
      },
    },
    templates: { list_row: LIST_TEMPLATE, card: CARD_TEMPLATE },
    /** What `{{item.…}}` reads in the templates. */
    item: TODO_ITEM_SCOPE,
    /** How a status looks: `icon` and `color` are the status option's (shared by every reader of the table: the table
     * editor, the board, the calendar, an Agent), the title's style is this control's `config.status_style`. */
    status_looks: {
      icons: STATUS_ICON_SVG, fold: FOLD_SVG,
      icon: 'a name of icons, or { entity_id } of an image of the Workspace', color: '#rrggbb or accent | green | amber | red | blue | purple | gray',
      defaults: { todo: { icon: 'circle', title: 'plain' }, doing: { icon: 'half', color: 'accent', title: 'plain' }, done: { icon: 'check', title: 'strike' }, skipped: { icon: 'dash', title: 'dim' }, other: { icon: 'circle', title: 'plain' } },
      closed: ['done', 'skipped'],
    },
    layouts: {
      list: {
        algorithm: 'list', template: 'list_row', item: { h: 38 }, gap: 2, order: 'order', indent: 20,
        tree: 'subtasks under their parent in tree order (the websdk\'s treeOf), each level indented; a folded parent hides its subtree',
        groups: 'open, then completed (folded): a top-level item moves to completed with its subtree once all of it is closed; a closed subtask stays under its open parent',
      },
      board: { algorithm: 'columns', template: 'card', by: 'status', column: { w: 260 }, gap: 8, order: 'order', tree: 'a subtask is a card of its own, in the column of its status, with its parent\'s title' },
    },
    gestures: [
      { role: 'check', press: 'complete or reopen: an open item becomes done, a closed one (done, skipped) goes back to the first status', long_press: 'choose among all statuses', writes: 'table.set_values status, done_at (the item only: a parent and its subtasks do not follow each other)' },
      { role: 'status', press: 'choose among all statuses', writes: 'table.set_values status, done_at' },
      { role: 'title', edit: 'title', writes: 'table.set_values title' },
      { role: 'fold', press: 'fold or unfold its subtasks', writes: 'nothing (the person\'s own view: folded)' },
      { role: 'assignee', press: 'choose the people it is assigned to', writes: 'table.set_values assignee' },
      {
        role: 'body', press: 'select; a second press opens the details',
        drag: 'reorder (list, column) or move to another column; in the list the pointer\'s horizontal place chooses the level, and a drop on the middle of a row makes it that item\'s last subtask',
        keys: 'Tab / Shift+Tab: indent (the last subtask of the item above) / outdent (the next sibling of its parent)',
        writes: 'table.set_values order (an order key between the neighbours), status, parent — one Commit',
      },
    ],
    events: {},
    actions: [
      { id: 'add', title: 'Add a to-do', writes: 'table.insert_records { title, status, order }; pasted text with indented lines becomes items and their subtasks' },
      { id: 'add_subtask', title: 'Add a subtask', writes: 'table.insert_records { title, status, order, parent }; the first one on a table without subtasks adds the parent field and the tree declaration (needs structure)' },
      { id: 'indent', title: 'Indent', writes: 'table.set_values parent, order' },
      { id: 'outdent', title: 'Outdent', writes: 'table.set_values parent, order' },
      { id: 'move_to', title: 'Move to…', writes: 'table.set_values parent, order (not under itself or its own subtasks)' },
      { id: 'skip', title: 'Mark not applicable', when: 'the status field has the option skipped', writes: 'table.set_values status: skipped' },
      { id: 'assign', title: 'Assign', writes: 'table.set_values assignee; the first one on a table without the field adds it (needs structure)' },
      { id: 'status_settings', title: 'Status settings', needs: ['structure'], writes: 'table.add_option / update_option / delete_option on status (label, index, icon, color); entity.set_props config.status_style' },
      { id: 'add_column', title: 'Add a column', needs: ['structure'], writes: 'table.add_option on status' },
      { id: 'copy_link', title: 'Copy link', link: '?block=<control>&record=<record>' },
      { id: 'annotate', title: 'Annotate', anchor: { kind: 'table_record' } },
      { id: 'open_page', title: 'Open as a page', link: '?block=<control>&page=control' },
      { id: 'delete', title: 'Delete', writes: 'table.delete_records: an item with subtasks goes with all of them (the count is shown first); "only this one" moves its subtasks up a level' },
    ],
    agent: TODO_CONTROL.agent,
  }
}

export function calendarContract(): Record<string, unknown> {
  return {
    manifest_version: 4,
    ident: { author_did: AUTHOR, name: 'calendar' },
    kind: 'builtin',
    version: CONTRACT_VERSION.calendar,
    title: 'Calendar',
    description: CALENDAR_CONTROL.summary,
    default_size: { w: 860, h: 620 },
    config_schema: {
      type: 'object',
      properties: {
        view: { enum: ['day', 'week', 'month', 'agenda'], default: 'week', title: 'View', description: 'agenda on a phone unless chosen' },
        week_start: { type: 'integer', minimum: 0, maximum: 6, title: 'First day of the week (0 = Monday … 6 = Sunday; default by language)' },
        day_start: { type: 'integer', minimum: 0, maximum: 23, default: 8, title: 'First hour shown' },
        show_todo: { type: 'boolean', default: true, title: 'Show due to-dos' },
        plan_fields: STOP_FIELDS_SCHEMA,
        colors: { type: 'object', title: 'Colour per bound table, by its entity id (#rrggbb)' },
        hidden: { type: 'array', items: { type: 'string' }, title: 'Tables not shown (entity ids)' },
      },
    },
    user_state: ['view', 'date', 'week_start', 'day_start', 'show_todo', 'hidden'],
    bindings: {
      plans: { accepts: ['buckyos.table-source'], many: true, explicit: true, title: 'Read-only schedule projections' },
      choices: { accepts: ['buckyos.table-source'], many: true, explicit: true, title: 'Selections for the bound schedules' },
      footprints: { accepts: ['buckyos.table-source'], schema_id: 'buckyos.footprint@1', explicit: true, title: 'Footprints' },
      events: { accepts: ['buckyos.table-source'], schema_id: 'buckyos.calendar@1', required: true, many: true, title: 'Calendars', owned: 'created with the control' },
      todo: { accepts: ['buckyos.table-source'], schema_id: 'buckyos.todo@1', many: true, title: 'To-do lists whose due dates are shown (a due date is moved by dragging; everything else is read only)' },
    },
    templates: { bar: BAR_TEMPLATE, block: BLOCK_TEMPLATE, agenda_row: AGENDA_TEMPLATE },
    layouts: {
      month: { algorithm: 'month', template: 'bar', lanes: 'per week, "+N more" beyond the cell', order: 'all-day and long first, then by start' },
      /** Items placed by a relative value (`D-3`, `D0T09:15`) of a table whose base date is not known. */
      pending: { algorithm: 'list', template: 'agenda_row', group: 'by base date (its name)', order: 'by day, all-day first, then by the clock as written', where: 'the top of the agenda; a line above the other views opens it' },
      week: { algorithm: 'time_grid', template: 'block', days: 7, all_day_row: 'bar', overlap: 'side by side, widening to the right' },
      day: { algorithm: 'time_grid', template: 'block', days: 1, all_day_row: 'bar' },
      agenda: { algorithm: 'agenda', template: 'agenda_row', group: 'by day' },
    },
    /** What a recurring event's write asks first: this occurrence, this and the following, or all (RFC 5545 semantics). */
    recurrence_scopes: ['one', 'following', 'all'],
    gestures: [
      {
        role: 'body', press: 'open the source record of a plan, or select an event and press it again to open details', drag: 'move events in 15-minute steps across days. Alt copies an event. A due to-do moves to another day. A projected plan cannot be dragged',
        writes: 'table.set_values start, end (or start_date, end_date) in one Commit; a recurring event asks the scope. A to-do: table.set_values due (needs update on the to-do table). A relative value stays relative (D-3 a day later is D-2), a concrete one concrete',
      },
      { role: 'resize-end', drag: 'change the end', writes: 'table.set_values end' },
      { role: 'background', press: 'create in place', drag: 'create over the dragged time', writes: 'table.insert_records { title, start, end }' },
    ],
    events: {},
    actions: [
      { id: 'skip', title: 'Skip this occurrence', writes: 'table.set_values ext.exdate (or a cancelled override)' },
      { id: 'set_base_date', title: 'Set the base date', when: 'a bound table has a base date that is not decided', writes: 'where the base date is kept: entity.set_keys base_date on the table (needs structure), table.set_values of the cell a { ref } names, or entity.set_props of the config property it names' },
      { id: 'duplicate', title: 'Duplicate', writes: 'table.insert_records' },
      { id: 'copy_link', title: 'Copy link', link: '?block=<control>&record=<record>&occ=<original start>' },
      { id: 'annotate', title: 'Annotate', anchor: { kind: 'table_record' } },
      { id: 'delete', title: 'Delete', writes: 'table.delete_records (a recurring event asks the scope)' },
    ],
    agent: CALENDAR_CONTROL.agent,
  }
}

export function mapContract(): Record<string, unknown> {
  return {
    manifest_version: 4,
    ident: { author_did: AUTHOR, name: 'map' },
    kind: 'builtin',
    version: CONTRACT_VERSION.map,
    title: 'Map',
    description: MAP_CONTROL.summary,
    default_size: { w: 720, h: 520 },
    config_schema: {
      type: 'object',
      properties: {
        day: {
          title: 'Day shown on a place map (default: all days)',
          oneOf: [{ type: 'integer', minimum: 1 }, { type: 'string', pattern: '^\\d{4}-\\d{2}-\\d{2}$', format: 'date' }, { enum: ['none', 'all'] },
            { type: 'object', properties: { $param: { type: 'string', pattern: '^[a-z0-9][a-z0-9_-]{0,63}$' } }, required: ['$param'], additionalProperties: false }],
        },
        show_unreferenced: { type: 'boolean', default: false, title: 'Include places with no visits on the unfiltered map' },
        lines: { type: 'boolean', default: true, title: 'Show route lines' },
        routes: MAP_ROUTES_SCHEMA,
        ...MAP_PHONE_PROPERTIES,
        place_detail: MAP_PLACE_DETAIL_SCHEMA,
        list: { type: 'object', properties: { entity_id: { type: 'string' } }, required: ['entity_id'] },
        stop_fields: MAP_STOP_FIELDS_SCHEMA, item_fields: ITEM_FIELDS_SCHEMA,
        travel_mode: { enum: [...TRAVEL_MODES], title: 'Travel mode of navigation links (absent: the maps app chooses)' },
        tile_url: { type: 'string', maxLength: 512, default: OSM_TILE_URL, title: 'Raster tile address (https, {z} {x} {y})' },
        tile_attribution: { type: 'string', maxLength: 256, title: `The tiles' credit, shown before "${OSM_ATTRIBUTION}"` },
        colors: { type: 'object', title: 'Colour per day ("1", "2", …: #rrggbb)' },
      },
    },
    user_state: ['day', 'lines', 'show_unreferenced'],
    bindings: {
      stops: { accepts: ['buckyos.table-source'], explicit: true, title: 'Visits' },
      photos: { accepts: ['buckyos.dir'], explicit: true, title: 'Place photos' },
      palette: { accepts: ['buckyos.table-source'], explicit: true, title: 'Route colours' },
      choices: { accepts: ['buckyos.table-source'], explicit: true, title: 'Choices' },
      footprints: { accepts: ['buckyos.table-source'], explicit: true, schema_id: 'buckyos.footprint@1', title: 'Footprints' },
      places: { accepts: ['buckyos.table-source'], schema_id: PLACE_SCHEMA_ID, required: true, many: true, title: 'Places', owned: 'created with the control' },
    },
    categories: [...PLACE_CATEGORIES],
    templates: { pin: PIN_TEMPLATE },
    layouts: {
      map: {
        algorithm: 'web_mercator', template: 'pin', anchor: 'the pin\'s bottom centre is the place (lat, lon)', tiles: 'config.tile_url, 256 px, only the visible ones',
        route: 'Routes by departure day, or the day in visiting order. Dashed pedestrian paths with walking distance and time per segment and day. Other modes use arcs.', unlocated: 'listed under the map',
      },
    },
    gestures: [
      { role: 'body', press: 'open the place', writes: 'nothing' },
      { role: 'background', drag: 'pan (one finger or the mouse)', wheel: 'zoom', pinch: 'zoom', writes: 'nothing' },
      { role: 'background', long_press: 'name a new place here', context_menu: 'add a place here', writes: 'on confirmation, table.insert_records { title, lat, lon, day?, date?, order? }' },
      { role: 'background', press: 'while placing: the point becomes the place\'s location', writes: 'table.set_values lat, lon in one Commit (a new place: table.insert_records { title, lat, lon, day, order })' },
    ],
    events: {},
    actions: [
      { id: 'add', title: 'Add a place', writes: 'table.insert_records { title, lat, lon, day?, order }' },
      { id: 'locate', title: 'Set the location on the map', writes: 'table.set_values lat, lon' },
      { id: 'show_current_location', title: 'Show this device’s current location on the map with permission', writes: 'nothing' },
      { id: 'share_location', title: 'With explicit confirmation, show your last location to all map readers including guests for 24 hours', writes: 'map.set_location { location: { lat, lon, avatar? } or null to withdraw }' },
      { id: 'routes', title: 'List, navigate and edit routes', writes: 'entity.set_props config.routes' },
      { id: 'plan_walks', title: 'Plan pedestrian paths and estimate walking distance and time', writes: 'nothing' },
      { id: 'prepare_walks', title: 'Prepare walking routes for visits', when: 'stop_fields.view_order, walk and prepare_walks are configured, with write access',
        writes: 'On request, save the routed walk and its input to the visit under read-set preconditions. Large paths use a workspace asset.' },
      { id: 'navigate_here', title: 'Navigate here', link: 'https://www.google.com/maps/dir/?api=1&destination=<lat,lon>' },
      { id: 'open_place', title: 'Open in maps', writes: 'nothing' },
      { id: 'share_place', title: 'Share a link to the place', writes: 'nothing' },
      { id: 'navigate_day', title: 'Navigate in order', link: 'Google Maps directions through the day\'s places in order: at most 3 waypoints a link on a phone, 9 otherwise, and 2,048 characters; a longer day is cut into consecutive links' },
      { id: 'copy_link', title: 'Copy link', link: '?id=<surface>&block=<control>&record=<record>&occ=place:<table>' },
      { id: 'annotate', title: 'Annotate', anchor: { kind: 'table_record' } },
      { id: 'delete', title: 'Delete', writes: 'table.delete_records' },
    ],
    agent: MAP_CONTROL.agent,
  }
}

export function paramsContract(): Record<string, unknown> {
  return {
    manifest_version: 4, ident: { author_did: AUTHOR, name: 'params' }, kind: 'builtin',
    version: CONTRACT_VERSION.params, title: PARAMS_CONTROL.title, description: PARAMS_CONTROL.summary,
    default_size: { w: 560, h: 60 }, config_schema: { type: 'object' }, user_state: [],
    bindings: {}, templates: {}, layouts: {}, gestures: [], agent: PARAMS_CONTROL.agent,
  }
}

export const CONTRACTS: Record<string, () => Record<string, unknown>> = { todo: todoContract, calendar: calendarContract, map: mapContract, params: paramsContract }

export function contractJson(kind: string): string {
  return JSON.stringify(CONTRACTS[kind](), null, 2) + '\n'
}
