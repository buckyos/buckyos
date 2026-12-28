import { Users } from 'lucide-react'
import { screenPoint, type Camera, type LatLon } from '@controls/map'
import { ObjectImage } from '../../../../../presentation/ObjectIcon'
import type { SharedLocation } from '../../../api/types'
import { useAiwsText } from '../../../useAiwsText'
import { hueStyle, initial } from '../../framework/faces'
import { anchorOf, ControlPanel, type AnchorRect } from '../data/ControlPopover'
import { controlInputProps } from '../registry'
import type { useMapLocations } from './useMapLocations'

export type LocationPanelState =
  | { kind: 'shareLocation'; anchor: AnchorRect; point: LatLon }
  | { kind: 'people'; anchor: AnchorRect; first?: string }

function Face({ person }: { person: SharedLocation }) {
  return (
    <span className="aiws-avatar is-static is-other" style={hueStyle(person.principal)} aria-hidden="true">
      <ObjectImage icons={[person.avatar ?? undefined]} className="aiws-avatar-img" fallback={initial(person.principal)} />
    </span>
  )
}

export function LocationPins({ cam, size, locations, active, open }: {
  cam: Camera
  size: { w: number; h: number }
  locations: SharedLocation[]
  active: boolean
  open: (panel: LocationPanelState) => void
}) {
  const { t, dateTime } = useAiwsText()
  if (!locations.length) return null
  const title = t('aiworkspace.map.people')
  return (
    <>
      {locations.map((p) => {
        const { x, y } = screenPoint(cam, size, p.lat, p.lon)
        if (x < -20 || x > size.w + 20 || y < 0 || y > size.h + 42) return null
        const label = `${p.principal} · ${dateTime(p.shared_ms)}`
        return (
          <button type="button" key={p.principal} className="aiws-map-person" {...controlInputProps(active)}
            style={{ left: x, top: y }} title={label} aria-label={label} data-testid="aiws-map-person" data-principal={p.principal}
            onClick={(e) => open({ kind: 'people', first: p.principal, anchor: anchorOf(e.currentTarget) })}>
            <Face person={p} />
          </button>
        )
      })}
      <button type="button" className="aiws-map-btn is-alone aiws-map-people" {...controlInputProps(active)} title={title}
        aria-label={title} data-testid="aiws-map-people" onClick={(e) => open({ kind: 'people', anchor: anchorOf(e.currentTarget) })}>
        <Users size={16} aria-hidden="true" />{locations.length}
      </button>
    </>
  )
}

export function LocationPanel({ panel, sharing, focus, close }: {
  panel: LocationPanelState
  sharing: ReturnType<typeof useMapLocations>
  focus: (point: LatLon) => void
  close: () => void
}) {
  const { t, dateTime } = useAiwsText()
  const { locations, principal, saving, save } = sharing
  const own = locations.some((p) => p.principal === principal)
  const submit = async (point: LatLon | null) => {
    if (await save(point)) close()
  }
  if (panel.kind === 'shareLocation') {
    return (
      <ControlPanel anchor={panel.anchor} label={t('aiworkspace.map.shareQuestion')} onClose={close} testId="aiws-map-consent">
        <div className="aiws-ctl-form aiws-map-consent">
          <div>{t('aiworkspace.map.shareAudience')}</div>
          <div className="aiws-ctl-form-actions">
            <button type="button" className="aiws-dc-ghostbtn" disabled={saving} onClick={close}>
              {own ? t('aiworkspace.map.keepPrevious') : t('aiworkspace.map.onlyMe')}
            </button>
            <button type="button" className="aiws-primary" disabled={saving || !sharing.canShare} onClick={() => void submit(panel.point)}>
              {t('aiworkspace.map.shareDay')}
            </button>
          </div>
        </div>
      </ControlPanel>
    )
  }
  const people = panel.first ? [...locations].sort((a, b) => Number(b.principal === panel.first) - Number(a.principal === panel.first)) : locations
  return (
    <ControlPanel anchor={panel.anchor} label={t('aiworkspace.map.people')} onClose={close} testId="aiws-map-people-panel">
      {own && <button className="aiws-danger-link aiws-map-withdraw" type="button" disabled={saving || !sharing.canShare} onClick={() => void submit(null)}>
        {t('aiworkspace.map.withdraw')}
      </button>}
      {!people.length && <div>{t('aiworkspace.map.noPeople')}</div>}
      {people.map((p) => (
        <button key={p.principal} className="aiws-map-person-row" type="button" onClick={() => { focus(p); close() }}>
          <Face person={p} />
          <span>{p.principal}<time dateTime={new Date(p.shared_ms).toISOString()}>{dateTime(p.shared_ms)}</time></span>
        </button>
      ))}
    </ControlPanel>
  )
}
