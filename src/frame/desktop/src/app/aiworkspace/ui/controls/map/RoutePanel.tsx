import { useState, type ReactNode } from 'react'
import { Bike, Bus, Car, Footprints, Navigation, Pencil, Plus } from 'lucide-react'
import { mapRoutes, navigationProvider, routeGeometry, segmentPoints, stopText, walkingTotal, type DayGroup, type LatLon, type MapRoute, type RouteSegment, type RouteStop } from '@controls/map'
import type { Json, KeyedContent } from '../../../api/types'
import { describeError } from '../../../api/session'
import { useStore } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { submitProps } from '../../blocks/ops'
import { RouteEditor, type RouteEditorProps } from './RouteEditor'
import { walkingSummary } from './walkingText'
import { groupLabel } from './PlaceDetail'

const icons = { walking: Footprints, transit: Bus, driving: Car, bicycling: Bike }

function directions({ from, to, mode }: Pick<RouteSegment, 'from' | 'to' | 'mode'>) {
  if (!from || !to || !stopText(from) || !stopText(to)) return null
  const provider = navigationProvider()
  const url = provider.url({ origin: from, destination: to, waypoints: [] }, { mode })
  return url.length <= provider.maxUrlLength ? url : null
}

interface RouteListProps {
  routes: MapRoute[]
  colors: Map<string, string>
  onShow?: (points: LatLon[]) => void
  onEdit?: (route: MapRoute) => void
}

export function RouteRows({ routes, colors, onShow, onEdit }: RouteListProps) {
  const text = useAiwsText()
  const { t } = text
  const title = (p: RouteStop | null) => p ? p.title || stopText(p) || t('aiworkspace.map.untitled') : t('aiworkspace.map.missingPlace')
  const endpoints = (part: MapRoute | RouteSegment, points: LatLon[], segment = false) => {
    const name = `${title(part.from)} → ${title(part.to)}`
    if (!onShow) return <span>{name}</span>
    const url = directions(part)
    return <>
      <button type="button" className="aiws-map-route-name" disabled={!points.length}
        title={t('aiworkspace.map.showRoute')} onClick={() => onShow(points)}>{name}</button>
      {url && <a className="aiws-map-route-go" target="_blank" rel="noopener" href={url}
        aria-label={t('aiworkspace.map.navigateRoute', { name })}><Navigation size={14} />{!segment && t('aiworkspace.map.navigate')}</a>}
    </>
  }
  return routes.map((r) => {
    const Icon = r.mode ? icons[r.mode] : Navigation
    const paths = r.segments.map(routeGeometry)
    const stats = walkingTotal(r.segments)
    const single = r.segments.length === 1 && r.segments[0].mode === r.mode
    return (
      <div className="aiws-map-route" key={r.index} data-testid={`aiws-map-route-${r.index}`}>
        <div className="aiws-map-route-head">
          <Icon size={17} color={colors.get(r.group)} aria-hidden="true" />
          {endpoints(r, paths.flat())}
          {onEdit && r.index >= 0 && <button type="button" className="aiws-dc-iconbtn" aria-label={t('aiworkspace.map.editRoute')} onClick={() => onEdit(r)}><Pencil size={14} /></button>}
        </div>
        <div className="aiws-map-route-mode">
          {r.mode ? t(`aiworkspace.map.mode.${r.mode}`) : r.method || t('aiworkspace.map.missingMode')}
          {single && r.segments[0].line && <> · {r.segments[0].line}</>}
          {stats.total > 0 && <strong className="aiws-map-distance"> · {r.mode !== 'walking' && t('aiworkspace.map.mode.walking') + ' '}{walkingSummary(text, stats)}</strong>}
          {r.segments.some((s) => s.mode !== 'walking' && !segmentPoints(s).length) && <> · {t('aiworkspace.map.routeIncomplete')}</>}
        </div>
        {!single && (
          <ol className="aiws-map-segments">
            {r.segments.map((s, i) => {
              const PartIcon = s.mode ? icons[s.mode] : Navigation
              return <li key={i}><PartIcon size={14} aria-hidden="true" /><strong>{s.line || (s.mode ? t(`aiworkspace.map.mode.${s.mode}`) : t('aiworkspace.map.missingMode'))}</strong>
                {endpoints(s, paths[i], true)}
                {s.mode === 'walking' && <small className="aiws-map-distance">{walkingSummary(text, walkingTotal([s]))}</small>}
              </li>
            })}
          </ol>
        )}
      </div>
    )
  })
}

export function RoutePanel({ containerId, configured, canEdit, routes, colors, onShow, groups, dateFmt, walkAction, ...editor }: RouteListProps &
  Pick<RouteEditorProps, 'places' | 'filter' | 'defaultMode'> & { containerId: string; configured?: Json; canEdit: boolean; groups: DayGroup[]; dateFmt: Intl.DateTimeFormat; walkAction: ReactNode }) {
  const text = useAiwsText()
  const { t } = text
  const store = useStore()
  const [editing, setEditing] = useState<{ route?: MapRoute; base?: Json } | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const edit = (route?: MapRoute) => {
    const original = route && mapRoutes(configured, editor.places).find((r) => r.index === route.index)
    setEditing({ route: original, base: configured })
    setError('')
  }
  const save = async (value: Json) => {
    if (!editing || !canEdit || busy) return
    setBusy(true)
    setError('')
    try {
      const read = await store.session.read<KeyedContent<{ config?: Record<string, Json> }>>(containerId)
      const current = read.content.payload.config?.routes
      if (JSON.stringify(current) !== JSON.stringify(editing.base)) {
        setError(t('aiworkspace.map.routesChanged'))
        return
      }
      const next = Array.isArray(current) ? [...current] : []
      if (value === null && editing.route) next.splice(editing.route.index, 1)
      else next[editing.route?.index ?? next.length] = value
      const outcome = await submitProps(store, {
        entityId: containerId, key: 'config', props: { routes: next.length ? next : null }, keyRevs: read.content.key_revs,
        label: t(value === null ? 'aiworkspace.map.deleteRoute' : editing.route ? 'aiworkspace.map.editRoute' : 'aiworkspace.map.addRoute'),
      })
      if (outcome?.status === 'accepted' || outcome?.status === 'saved_locally') setEditing(null)
      else if (outcome?.status === 'rejected') setError(t('aiworkspace.datactl.rejected', { reason: outcome.errors?.[0]?.detail ?? outcome.detail ?? outcome.code }))
      else setError(t('aiworkspace.map.routesChanged'))
    } catch (e) { setError(describeError(e)) }
    finally { setBusy(false) }
  }
  if (canEdit && editing) return (
    <RouteEditor {...editor} route={editing.route} busy={busy} error={error} onSave={save} onCancel={() => setEditing(null)} />
  )
  return (
    <div className="aiws-map-list" data-testid="aiws-map-route-rows">
      {walkAction}
      {groups.map((group) => {
        const totals = walkingTotal(routes.filter((r) => r.group === group.key).flatMap((r) => r.segments))
        return totals.total > 0 && <div key={group.key} className="aiws-map-walking-total">
          <Footprints size={15} color={colors.get(group.key)} aria-hidden="true" />
          {groupLabel(t, group, dateFmt)} · {t('aiworkspace.map.walkTotal')}<strong>{walkingSummary(text, totals)}</strong>
        </div>
      })}
      <RouteRows routes={routes} colors={colors} onShow={onShow} onEdit={canEdit ? edit : undefined} />
      {!routes.length && <div className="aiws-map-list-note">{t(editor.places.length < 2 ? 'aiworkspace.map.needPlaces' : 'aiworkspace.map.noRoutes')}</div>}
      {canEdit && <button type="button" className="aiws-dc-ghostbtn" disabled={editor.places.length < 2}
        onClick={() => edit()}><Plus size={14} />{t('aiworkspace.map.addRoute')}</button>}
    </div>
  )
}
