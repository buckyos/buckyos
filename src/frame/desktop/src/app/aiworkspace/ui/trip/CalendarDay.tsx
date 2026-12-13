import { relativeDayNumber, REL_MAX } from 'buckyos'
import type { TableBase } from '../../api/types'
import { useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useSurfaceConfig } from '../canvas/surfaceManage'
import { useSchedule } from '../controls/schedule/state'
import { tripOf } from './pages'

export function CalendarDay({ surface, source, date, base }: { surface: string; source: string; date: string; base?: TableBase | null }) {
  const ui = useWorkspaceUi()
  const { t } = useAiwsText()
  const trip = tripOf(useSurfaceConfig(surface).config.trip)
  const schedule = useSchedule(trip?.overview.entity_id, 'bar')
  const day = relativeDayNumber('date', date, { base })
  if (!trip || source !== trip.stops.entity_id || schedule.stopsId !== source || !schedule.enabled || day == null || day < 0 || day > REL_MAX) return null
  return <button type="button" className="aiws-cal-today" data-testid="trip-calendar-day" title={date} onClick={() => {
    schedule.update({ day: 'D' + day })
    ui.openEntity(trip.overview.entity_id)
  }}>{t('aiworkspace.scene.trip.map')} · D{day}</button>
}
