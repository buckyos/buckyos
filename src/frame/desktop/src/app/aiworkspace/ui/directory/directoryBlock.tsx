/* eslint-disable react-refresh/only-export-components -- a Block definition and its renderers, not a component module */
/* The directory Block (框架 PRD §7.4 "目录 Block"): shows a `buckyos.dir` on a free canvas or a flow page; its editor is
 * the directory's standard editor (DirectoryEditor, `embedded`). On a free canvas the Block shows a compact listing
 * until "edit content" (or the toolbar's "add"); in view mode it can be browsed and previewed; on a flow page the editor
 * is live (a phone edits it there). Offered in the "insert…" catalog under data, not as a standing toolbar button. */

import { useCallback } from 'react'
import { useEntity, useLoad, useStore, useVersion } from '../../state/hooks'
import type { CellPayload, KeyedContent } from '../../api/types'
import { setPropsOp } from '../blocks/ops'
import { submitDirectory } from './ops'
import { photoLabels, type PhotoConfig } from './photos'
import { FolderOpen, Plus } from 'lucide-react'
import { aiwsT } from '../../i18n'
import { useAiwsText } from '../../useAiwsText'
import { sourceLabel } from '../blocks/affordances'
import { requestIntent } from '../blocks/editorToolbar'
import { cellOp, createOp } from '../blocks/ops'
import { blockRegistry, type BlockDefinition, type ConfigField, type RenderContext } from '../blocks/registry'
import { freeTableName } from '../controls/data/source'
import { PrintDirectory } from '../../print/renderer/PrintDirectory'
import { DirectoryEditor } from './DirectoryEditor'

function DirectoryStatic(context: RenderContext) {
  if (!context.source) return null
  if (context.mode === 'print') return <PrintDirectory id={context.source.entity_id} payload={context.payload} />
  return <div className="aiws-block-static aiws-block-directory"><DirectoryEditor entityId={context.source.entity_id} size="embedded" variant="static" cellId={context.cell.entity_id} payload={context.payload} /></div>
}

function DirectoryView(context: RenderContext) {
  if (!context.source) return null
  return <div className="aiws-block-static aiws-block-directory"><DirectoryEditor entityId={context.source.entity_id} size="embedded" variant="browse" cellId={context.cell.entity_id} payload={context.payload} printing={context.mode === 'print'} /></div>
}

function DirectoryBlockEditor(context: RenderContext) {
  if (!context.source) return null
  return (
    <div className="aiws-block-static aiws-block-directory">
      <DirectoryEditor entityId={context.source.entity_id} size="embedded" variant="edit" readOnlyReason={context.readOnlyReason} cellId={context.cell.entity_id} payload={context.payload} printing={context.mode === 'print'} />
    </div>
  )
}

function DirectorySimplified(context: RenderContext) {
  const { t } = useAiwsText()
  return <div className="aiws-block-simplified">{t('aiworkspace.directory.simplified', { name: context.source?.title ?? context.source?.name ?? context.payload.title ?? '' })}</div>
}

const canAdd = (context: RenderContext) => context.mode === 'edit' && context.readOnlyReason === null && Boolean(context.source?.capabilities.some((c) => c === 'update' || c === 'append')) && !context.source?.source

const photoText = (k: string) => aiwsT(photoLabels[k])
const choice = (key: string, values: string[]): ConfigField => ({
  key, get label() { return photoText(key) }, kind: 'select', default: values[0],
  options: values.map((value) => ({ value, get label() { return photoText(key === 'wall_sort' && value === 'mine' ? 'personal' : value) } })),
})
function jsonField(key: string): ConfigField {
  return { key, get label() { return photoText(key) }, kind: 'textarea',
    get: ({ payload }) => JSON.stringify(payload.config?.[key] ?? null, null, 2),
    patch: (_, v) => {
      try {
        const value = v ? JSON.parse(String(v)) : null
        if (key === 'presets' && value && (!Array.isArray(value) || value.some((p) => !p?.id || !p.name) || new Set(value.map((p) => p.id)).size !== value.length)) return {}
        return { [key]: value }
      } catch { return {} }
    } }
}
const wallFields: ConfigField[] = [
  choice('wall_group',['place','day']), { key:'target', get label() { return photoText('target') },kind:'number',min:1,max:1000,default:8 },
  choice('wall_sort',['total','avg','mine']), jsonField('wall_filter'), choice('caption',['day_place','place','date','none']),
  choice('background',['cork','linen','slate']),choice('frame',['instant','dark','plain']),
]

function BoundWall(context: RenderContext) {
  const store = useStore()
  const config = context.payload.config as PhotoConfig | undefined
  const id = config?.source?.cell_id ?? ''
  const source = useEntity(id)
  const dir = context.payload.bindings?.directory?.entity_id
  const valid = !!dir && source?.view_type === 'directory' && !source.deleted && source.source_id === dir
  const version = useVersion('e:' + id)
  const load = useCallback(async () => valid ? (await store.session.read<KeyedContent<CellPayload>>(id)).content.payload : null,[store,id,valid])
  const { data, error } = useLoad(load,version)
  const canBind = context.mode === 'edit' && context.cell.capabilities.includes('update')
  const bind = async (cell_id:string) => {
    const entity_id = store.outline.get(cell_id)?.source_id
    if (!entity_id) return
    await submitDirectory(store,'wall:'+context.cell.entity_id,photoText('bind'),[
      setPropsOp(context.cell.entity_id,'bindings',{ directory:{ entity_id } },context.keyRevs),
      setPropsOp(context.cell.entity_id,'config',{ source:{cell_id}, picks:null },context.keyRevs),
    ])
  }
  if (!valid || !data || data.source_ref?.entity_id !== dir) return <div className="aiws-dir-empty">
    <span>{error ?? photoText('bind')}</span>
    {canBind && <select aria-label={photoText('bind')} value="" onChange={(e) => void bind(e.target.value).catch((err) => store.notify('error',String(err)))}>
      <option value="">{photoText('bind')}</option>
      {store.outline.all().filter((e) => e.view_type === 'directory' && !e.deleted && e.source_id).map((e) =>
        <option key={e.entity_id} value={e.entity_id}>{e.title ?? e.name ?? e.source_id} · {e.entity_id}</option>)}
    </select>}
  </div>
  const payload: CellPayload = { ...data, config: { ...data.config, picks: [], ...context.payload.config, wall:true } }
  if (context.mode === 'print') return <PrintDirectory id={dir} payload={payload} />
  return <div className="aiws-block-static aiws-block-directory"><DirectoryEditor entityId={dir} size="embedded" cellId={context.cell.entity_id} payload={payload}
    variant={context.mode === 'edit' ? 'edit' : 'browse'} standalone={id} /></div>
}

const wallDefinition: BlockDefinition = {
  type:'photo_wall',version:1,get title() { return photoText('wall') },accepts:[],allowNoSource:true,pureUi:true,
  defaultSize:{w:720,h:480},cost:{editor:true,html:false},catalog:{group:'data',get description() { return photoText('bind') },needs:'none'},
  Static:BoundWall,View:BoundWall,Editor:BoundWall,configFields:wallFields,
  create:(args) => [cellOp(args,'photo_wall',undefined)],
}

export const directoryDefinition: BlockDefinition = {
  type: 'directory', version: 1, get title() { return aiwsT('aiworkspace.directory.blockTitle') }, accepts: ['buckyos.dir'], allowNoSource: false,
  defaultSize: { w: 480, h: 360 }, cost: { editor: true, html: false },
  Static: DirectoryStatic, View: DirectoryView, Editor: DirectoryBlockEditor, Simplified: DirectorySimplified,
  catalog: { group: 'data', get description() { return aiwsT('aiworkspace.directory.blockDescription') }, needs: 'none' },
  configFields: [
    choice('layout',['list','grid','photos']),choice('sort',['name','captured','added','rating']),
    { key:'desc',get label() { return photoText('desc') },kind:'boolean' },choice('group',['none','day','added_by','place']),
    choice('size',['m','s','l']),choice('accept',['any','media']),jsonField('presets'),jsonField('mobile_album'),
    { key:'preset',get label() { return photoText('preset') },kind:'text' },
    { key:'wall',get label() { return photoText('wall') },kind:'boolean' },choice('mode',['all','wall']),
    ...['places','items'].map((key):ConfigField => ({ key, get label() { return photoText(key) },kind:'text',
      get: ({payload}) => payload.bindings?.[key]?.entity_id ?? '',
      ops: async (ctx,_,value) => [setPropsOp(ctx.cell.entity_id,'bindings',{ [key]:value ? {entity_id:value} : null },ctx.keyRevs)] })),
    ...wallFields,
  ],
  actions: [
    { id: 'edit', get label() { return aiwsT('aiworkspace.blocks.action.editContent') }, modes: ['edit'], needs: ['update'], onSource: true, run: (context) => context.activateEditor(), key: 'Enter' },
    // while editing, the editor's own head has the tools
    { id: 'directory-add', icon: Plus, primary: true, get label() { return aiwsT('aiworkspace.directory.add.title') }, modes: ['edit'], when: (context) => !context.editorActive && canAdd(context),
      run: (context, store) => { requestIntent(store, context.cell.entity_id, 'add'); context.activateEditor() } },
  ],
  hover: (context) => sourceLabel(context, FolderOpen),
  create: (args) => {
    if (args.existingSourceId) return [cellOp(args, 'directory', args.existingSourceId)]
    const name = freeTableName(args.store, args.contentFolderId, args.title || aiwsT('aiworkspace.directory.defaultName'))
    return [createOp(args.dataId, 'buckyos.dir', args.contentFolderId, args.dataOrderKey, { members: {} }, name), cellOp(args, 'directory', args.dataId)]
  },
}

let registered = false
/** Register the directory Block once (idempotent), like the other built-in definitions. */
export function registerDirectoryBlock() {
  if (registered) return
  registered = true
  blockRegistry.register(directoryDefinition)
  blockRegistry.register(wallDefinition)
}
