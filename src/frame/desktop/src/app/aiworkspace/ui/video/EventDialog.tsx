/* What a shot belongs to (G1): a record of a table or calendar of this Workspace, or a page or document of it. */

import { useState } from 'react'
import type { EventLink } from '@video/model.ts'
import { STUDIO } from '@video/studio.ts'
import type { EntityEnvelope } from '../../api/types'
import { useOutlineVersion, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { DirDialog } from '../directory/parts'
import { RecordPicker } from '../table/recordRefs'

const nameOf = (e: EntityEnvelope) => e.title || e.name || e.entity_id

export function EventDialog({ onPick, onClose }: { onPick: (target: EventLink['target']) => void; onClose: () => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  useOutlineVersion()
  const mine = (e: EntityEnvelope) => !e.deleted && e.capabilities.includes('read') && !e.entity_id.startsWith(`${STUDIO}-`)
  const tables = store.outline.all().filter((e) => e.type_id === 'buckyos.table-source' && mine(e))
  const pages = store.outline.all().filter((e) => e.kind === 'surface' && mine(e))
  const [table, setTable] = useState(tables[0]?.entity_id ?? '')
  return (
    <DirDialog label={t('aiworkspace.video.tieEvent')} testId="aiws-video-event-dialog" onClose={onClose} actions={<button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>}>
      <label className="aiws-field">{t('aiworkspace.video.eventFrom')}
        <select value={table} data-testid="aiws-video-event-table" onChange={(e) => setTable(e.target.value)}>
          {tables.map((e) => <option key={e.entity_id} value={e.entity_id}>{nameOf(e)}</option>)}
          {pages.length > 0 && <option value="">{t('aiworkspace.video.eventPage')}</option>}
        </select>
      </label>
      {table ? <RecordPicker key={table} tableId={table} onPick={(id) => { if (id) onPick({ entity_id: table, record_id: id }) }} />
        : pages.length === 0 ? <p>{t('aiworkspace.video.noEvents')}</p>
          : <ul className="aiws-video-pagelist">{pages.map((e) => <li key={e.entity_id}><button type="button" onClick={() => onPick({ entity_id: e.entity_id })}>{nameOf(e)}</button></li>)}</ul>}
    </DirDialog>
  )
}
