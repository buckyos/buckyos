/* The official map control (官网京都故事 TODO T18–T20): a code-registered data control showing standard place tables
 * (`places`, `buckyos.place@1`, a list) on a map. Which tables is settled by on_bind from its contract (none → one is
 * created, otherwise all of them; data/binding.ts); "Place tables shown…" re-binds. Its properties: the tile address
 * and credit (`config.tile_url`, `config.tile_attribution`; OpenStreetMap's by default) and the travel mode of its
 * navigation links. */

import { CONTRACT_VERSION } from '@controls/contracts'
import { MAP_PLACE_DETAIL_SCHEMA } from '@controls/placeDetail'
import { Car, Globe, Map as MapIcon, Type } from 'lucide-react'
import { isTileTemplate, MAP_CONTROL, MAP_KIND, MAP_PHONE_PROPERTIES, MAP_ROUTES_SCHEMA, OSM_TILE_URL, PLACES_BINDING, TRAVEL_MODES } from '@controls/map'
import { ITEM_FIELDS_SCHEMA, MAP_STOP_FIELDS_SCHEMA } from '@controls/stops'
import { solveBox } from '@controls/solve'
import type { Json, KeyedContent, Operation } from '../../../api/types'
import { aiwsT } from '../../../i18n'
import type { WorkspaceStore } from '../../../state/store'
import type { ConfigField, RenderContext } from '../../blocks/registry'
import { DataFlow } from '../data/DataFlow'
import { controlKey } from '../data/keys'
import type { ContainerDefinition } from '../registry'
import { MapBody } from './MapBody'

/** One key of the control's `config` (null removes it), guarded by the version it was read at. */
const configOps = (key: string, parse: (value: Json | null) => Json | null | undefined) =>
  async (context: RenderContext, store: WorkspaceStore, value: Json | null): Promise<Operation[]> => {
    const next = parse(value)
    if (next === undefined) return []
    const id = context.cell.entity_id
    const read = await store.session.read<KeyedContent<Record<string, Json>>>(id)
    return [{ op: 'entity.set_props', entity_id: id, key: 'config', props: { [key]: next }, expect: { [key]: read.content.key_revs[`p:config.${key}`] ?? 0 } }]
  }
const configOf = (context: RenderContext) => (context.cell.config ?? {}) as Record<string, Json>

const fields: ConfigField[] = [
  { key: 'travel_mode', id: 'map-travel-mode', get label() { return aiwsT('aiworkspace.map.travelMode') }, kind: 'select', icon: Car,
    get options() {
      return [
        { value: '', label: aiwsT('aiworkspace.map.mode.auto') },
        { value: 'driving', label: aiwsT('aiworkspace.map.mode.driving') },
        { value: 'walking', label: aiwsT('aiworkspace.map.mode.walking') },
        { value: 'bicycling', label: aiwsT('aiworkspace.map.mode.bicycling') },
        { value: 'transit', label: aiwsT('aiworkspace.map.mode.transit') },
      ]
    },
    get: (context) => configOf(context).travel_mode ?? '',
    ops: configOps('travel_mode', (v) => (typeof v === 'string' && (TRAVEL_MODES as readonly string[]).includes(v) ? v : null)) },
  { key: 'tile_url', id: 'map-tile-url', get label() { return aiwsT('aiworkspace.map.tileUrl') }, kind: 'text', icon: Globe,
    get: (context) => configOf(context).tile_url ?? OSM_TILE_URL,
    ops: (context, store, value) => configOps('tile_url', (v) => {
      const text = typeof v === 'string' ? v.trim() : ''
      if (!text || text === OSM_TILE_URL) return null
      if (isTileTemplate(text)) return text
      store.notify('error', aiwsT('aiworkspace.map.tileUrlInvalid'))
      return undefined
    })(context, store, value) },
  { key: 'tile_attribution', id: 'map-tile-attribution', get label() { return aiwsT('aiworkspace.map.tileAttribution') }, kind: 'text', icon: Type,
    when: (context) => isTileTemplate(configOf(context).tile_url),
    get: (context) => configOf(context).tile_attribution ?? '',
    ops: configOps('tile_attribution', (v) => (typeof v === 'string' && v.trim() ? v.trim().slice(0, 256) : null)) },
]

export const mapControl: ContainerDefinition = {
  kind: MAP_KIND, version: CONTRACT_VERSION.map, get title() { return aiwsT('aiworkspace.map.title') }, icon: MapIcon,
  get description() { return aiwsT('aiworkspace.map.description') },
  configSchema: {
    type: 'object',
    properties: {
      day: { type: ['integer', 'string', 'object'] }, show_unreferenced: { type: 'boolean' }, lines: { type: 'boolean' }, routes: MAP_ROUTES_SCHEMA, stop_fields: MAP_STOP_FIELDS_SCHEMA, item_fields: ITEM_FIELDS_SCHEMA, travel_mode: { enum: [...TRAVEL_MODES] },
      list: { type: 'object', properties: { entity_id: { type: 'string' } }, required: ['entity_id'] },
      ...MAP_PHONE_PROPERTIES,
      place_detail: MAP_PLACE_DETAIL_SCHEMA,
      tile_url: { type: 'string', maxLength: 512 }, tile_attribution: { type: 'string', maxLength: 256 }, colors: { type: 'object' },
    },
  },
  children: { accepts: [], containers: false },
  sizing: 'box',
  defaultSize: { w: 720, h: 520 },
  layout: { direction: 'bottom_up', algorithm: 'fixed', solve: solveBox },
  Body: MapBody,
  Flow: ({ containerId, mode }) => <DataFlow containerId={containerId} mode={mode} height={480} />,
  // its tables are settled by on_bind (the contract's `places`: none → created, otherwise all of them)
  create: (args) => [
    { op: 'entity.create', entity_id: args.cellId, type_id: 'buckyos.container', parent_id: args.parentId, order_key: args.orderKey,
      placement: { x: Math.round(args.placement.x), y: Math.round(args.placement.y), w: Math.round(args.placement.w), h: Math.round(args.placement.h) },
      payload: { kind: MAP_KIND, layout: { mode: 'data' }, title: args.title || aiwsT('aiworkspace.map.title'),
        ...(args.existingSourceId ? { bindings: { [PLACES_BINDING]: [{ entity_id: args.existingSourceId }] } } : {}) } },
  ] as never,
  configFields: fields,
  keys: (ctx, event) => controlKey(ctx.containerId, event),
  agent: MAP_CONTROL,
}
