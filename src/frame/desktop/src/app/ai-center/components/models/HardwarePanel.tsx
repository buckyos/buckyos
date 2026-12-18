import { useState, type FormEvent } from 'react'
import { RefreshCw } from 'lucide-react'
import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useI18n } from '../../../../i18n/provider'
import { formatBytes } from '../../../settings/components/shared/format'
import { Modal } from '../shared/Modal'
import { Switch } from '../shared/Switch'
import { useLocalHardware, type LocalModelsView } from '../../hooks/use-local-models'
import {
  DEVICE_AUTO, ENGINE_MIN_OS, limitGbToMb, mbToGb, osVersionAtLeast, POOL_MEM,
  type BackendStatus, type EngineNodeStatus, type LmEngineView, type LmNodeHardware, type ModelPool,
} from '../../datamodel/local-models'
import { mbBytes, unavailableText } from './local-format'

const muted = { color: 'var(--cp-muted)' }
const message = (error: unknown) => (error instanceof Error ? error.message : String(error))
const ADVICE = new Set(['cuda', 'rocm', 'vulkan', 'metal', 'cpu'])

/** Hardware and engines of each node (§4.12 L9-3): devices, memory for local models, engines and their backends. Only
 * the node local-models runs on (`model_node`) runs model Apps and can be changed; the others are shown read-only. */
export function HardwarePanel({ lm, onClose }: { lm: LocalModelsView; onClose: () => void }) {
  const { t } = useI18n()
  const { hardware, engines } = useLocalHardware(true)
  const refresh = async () => {
    await Promise.all([hardware.mutate(), engines.mutate(), lm.refresh()])
  }
  const failed = hardware.error ?? engines.error
  const modelNode = hardware.data?.model_node ?? ''
  const nodes = [...hardware.data?.nodes ?? []].sort((a, b) => Number(b.node_id === modelNode) - Number(a.node_id === modelNode))

  return <Modal title={t('aiCenter.local.hw.title')} onClose={onClose} testId="local-hardware-panel">
    {failed && <p role="alert" className="aic-notice mb-3 text-[13px]" data-tone="warning">{(failed as { unavailable?: boolean }).unavailable ? t('aiCenter.local.unavailable') : message(failed)}</p>}
    {!hardware.data && !failed && <p role="status" className="flex items-center gap-2 py-6 text-sm" style={muted}><LoadingOrb size={16} decorative />{t('aiCenter.local.hw.loading')}</p>}
    <div className="flex flex-col gap-6">
      {nodes.map((node) => <NodeHardware key={node.node_id} node={node} lm={lm} multiple={nodes.length > 1}
        modelNode={modelNode}
        engines={engines.data?.nodes.find((item) => item.node_id === node.node_id)?.engines ?? []} onChanged={refresh} />)}
    </div>
  </Modal>
}

function NodeHardware({ node, engines, lm, multiple, modelNode, onChanged }: {
  node: LmNodeHardware
  engines: LmEngineView[]
  lm: LocalModelsView
  multiple: boolean
  /** The node that runs model Apps; any other node is read-only. */
  modelNode: string
  onChanged: () => Promise<void>
}) {
  const { t, locale } = useI18n()
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const status = node.status
  const enabled = status?.enabled ?? node.settings.enabled

  const call = async (work: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await work()
      await onChanged()
    } catch (failed) {
      setError(message(failed))
    } finally {
      setBusy(false)
    }
  }

  const engineIds = [...new Set([...engines.map((engine) => engine.id), ...Object.keys(status?.engines ?? {})])]
  const readOnly = node.node_id !== modelNode

  return <section aria-label={node.node_id} className="flex flex-col gap-4" data-testid="local-hardware-node" data-node={node.node_id}>
    {(multiple || status) && <p className="text-xs" style={muted} data-testid="local-hardware-platform">
      <span className="aic-id">{node.node_id}</span>{status ? ` · ${status.platform}` : ''}
      {status?.os_version ? ` · ${status.platform.startsWith('darwin') ? t('aiCenter.local.hw.macos', undefined, { version: status.os_version }) : status.os_version}` : ''}
    </p>}
    {readOnly
      ? <p className="aic-notice text-[13px]" data-testid="local-hardware-readonly">{t('aiCenter.local.hw.otherNode', undefined, { node: modelNode })}</p>
      : <div className="flex items-center justify-between gap-3">
        <span className="text-sm">{t('aiCenter.local.hw.enabled')}</span>
        <Switch checked={enabled} disabled={busy} label={t('aiCenter.local.hw.enabled')} testId="local-hardware-enabled"
          onChange={(checked) => void call(() => lm.api.setDevice({ node_id: node.node_id, enabled: checked }))} />
      </div>}
    {error && <p role="alert" className="aic-ink-error break-words text-xs">{error}</p>}
    {!status ? <p className="aic-notice text-[13px]">{t('aiCenter.local.hw.noStatus')}</p> : <>
      <div>
        <h4 className="aic-section-title mb-2">{t('aiCenter.local.hw.devices')}</h4>
        {status.devices.length ? <ul className="flex flex-col gap-2">
          {status.devices.map((device) => <li key={device.id} className="aic-inset px-3 py-2 text-sm" data-testid="local-hardware-device">
            <p className="font-medium">{device.name}</p>
            <p className="mt-0.5 text-xs" style={muted}>
              {[device.vram_mb !== undefined ? t('aiCenter.local.hw.vram', undefined, { size: formatBytes(mbBytes(device.vram_mb), locale) }) : null,
                device.unified ? t('aiCenter.local.hw.unified') : null,
                device.driver_version ? t('aiCenter.local.hw.driver', undefined, { version: device.driver_version }) : null].filter(Boolean).join(' · ')}
            </p>
          </li>)}
        </ul> : <p className="text-[13px]" style={muted}>{t('aiCenter.local.hw.noGpu')}</p>}
      </div>
      <div>
        <h4 className="aic-section-title mb-2">{t('aiCenter.local.hw.memory')}</h4>
        <div className="flex flex-col gap-2">
          {status.pools.map((pool) => <PoolLimit key={pool.name} pool={pool} label={pool.name === POOL_MEM ? t('aiCenter.local.hw.pool.mem') : status.devices.find((device) => device.id === (pool.device ?? pool.name))?.name ?? pool.name}
            disabled={busy} readOnly={readOnly} onSave={(limit) => call(() => lm.api.setDevice({ node_id: node.node_id, pool: pool.name, ...(limit !== undefined ? { limit_mb: limit } : {}) }))} />)}
        </div>
      </div>
      <div>
        <h4 className="aic-section-title mb-2">{t('aiCenter.local.hw.engines')}</h4>
        <div className="flex flex-col gap-3">
          {engineIds.map((id) => <EngineBlock key={id} nodeId={node.node_id} engine={engines.find((item) => item.id === id)} id={id}
            status={status.engines[id] ?? engines.find((item) => item.id === id)?.node} osVersion={status.os_version} disabled={busy} readOnly={readOnly}
            onSelect={(backend) => call(() => lm.api.selectEngine({ node_id: node.node_id, engine: id, backend, detect: false }))}
            onDetect={() => call(() => lm.api.selectEngine({ node_id: node.node_id, engine: id, detect: true }))} />)}
        </div>
      </div>
    </>}
  </section>
}

function PoolLimit({ pool, label, disabled, readOnly, onSave }: { pool: ModelPool; label: string; disabled: boolean; readOnly: boolean; onSave: (limit: number | undefined) => Promise<void> }) {
  const { t, locale } = useI18n()
  const initial = pool.limit_mb !== undefined ? String(mbToGb(pool.limit_mb)) : ''
  const [value, setValue] = useState(initial)
  const [invalid, setInvalid] = useState(false)
  const inputId = `pool-limit-${pool.name}`
  const changed = value.trim() !== initial

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const limit = limitGbToMb(value, pool)
    setInvalid(limit === null)
    if (limit !== null) void onSave(limit)
  }

  return <form className="aic-inset flex flex-col gap-2 px-3 py-2.5" onSubmit={submit} noValidate data-testid="local-hardware-pool" data-pool={pool.name}>
    <div>
      <p className="text-sm font-medium">{label}</p>
      <p className="mt-0.5 text-xs" style={muted}>{t('aiCenter.local.hw.pool.summary', undefined, { total: formatBytes(mbBytes(pool.total_mb), locale), reserved: formatBytes(mbBytes(pool.reserved_mb), locale) })}</p>
    </div>
    {!readOnly && <>
      <label htmlFor={inputId} className="text-xs" style={muted}>{t('aiCenter.local.hw.pool.limit')}</label>
      <div className="flex flex-wrap items-center gap-2">
        <input id={inputId} className="aic-field aic-q-touch w-28" inputMode="decimal" value={value} placeholder={t('aiCenter.local.hw.pool.noLimit')}
          onChange={(event) => { setValue(event.target.value); setInvalid(false) }} disabled={disabled} aria-invalid={invalid} />
        {changed && <button type="submit" className="aic-btn aic-q-touch" data-size="sm" disabled={disabled}>{t('common.save')}</button>}
      </div>
    </>}
    {invalid && <p role="alert" className="aic-ink-error text-xs">{t('aiCenter.local.hw.pool.invalid', undefined, { max: mbToGb(pool.total_mb) })}</p>}
    <p className="text-xs" style={muted}>{t('aiCenter.local.hw.pool.capacity', undefined, { size: formatBytes(mbBytes(pool.capacity_mb), locale) })}</p>
  </form>
}

function EngineBlock({ id, engine, status, osVersion, disabled, readOnly, onSelect, onDetect, nodeId }: {
  id: string
  nodeId: string
  engine: LmEngineView | undefined
  status: EngineNodeStatus | undefined
  /** The node's OS version: an engine whose build needs a newer one says so in place of the raw reason. */
  osVersion: string | undefined
  disabled: boolean
  /** A node that does not run model Apps: no detection, no backend choice. */
  readOnly: boolean
  onSelect: (backend: string) => Promise<void>
  onDetect: () => Promise<void>
}) {
  const { t } = useI18n()
  const [detecting, setDetecting] = useState(false)
  const selectId = `engine-backend-${nodeId}-${id}`
  const backends = status?.backends ?? []
  const minOs = ENGINE_MIN_OS[id]
  const osTooOld = minOs !== undefined && osVersionAtLeast(osVersion, minOs) === false

  return <div className="aic-inset flex flex-col gap-3 px-3 py-2.5" data-testid="local-hardware-engine" data-engine={id}>
    <div className="flex flex-wrap items-start justify-between gap-2">
      <div className="min-w-0">
        <p className="text-sm font-medium">{engine?.display_name ?? id}{engine?.version ? <span className="aic-id ml-2 text-xs font-normal" style={muted}>{engine.version}</span> : null}</p>
        <p className="mt-0.5 flex items-center gap-1.5 text-xs">
          <span className="aic-dot" data-tone={status?.selected ? 'ok' : 'error'} />
          {status?.selected ? t('aiCenter.local.hw.using', undefined, { backend: status.selected }) : t('aiCenter.local.hw.noBackend')}
        </p>
        {osTooOld
          ? <p className="aic-ink-error mt-0.5 break-words text-xs" data-testid="local-hardware-engine-os">{t('aiCenter.local.hw.needsOs', undefined, { min: minOs, version: osVersion ?? '' })}</p>
          : status?.reason && <p className="aic-ink-error mt-0.5 break-words text-xs">{status.reason}</p>}
      </div>
      {!readOnly && <button type="button" className="aic-btn aic-btn-ghost aic-q-touch" data-size="sm" disabled={disabled}
        onClick={() => { setDetecting(true); void onDetect() }}>
        <RefreshCw size={14} strokeWidth={1.5} />{t('aiCenter.local.hw.detect')}
      </button>}
    </div>
    {detecting && <p role="status" className="text-xs" style={muted}>{t('aiCenter.local.hw.detecting')}</p>}
    {!readOnly && <label className="flex flex-col gap-1.5 text-xs" htmlFor={selectId}>
      <span style={muted}>{t('aiCenter.local.hw.backend')}</span>
      <select id={selectId} className="aic-field aic-q-touch w-full sm:w-56" value={status?.requested ?? DEVICE_AUTO} disabled={disabled || !status}
        onChange={(event) => void onSelect(event.target.value)}>
        <option value={DEVICE_AUTO}>{t('aiCenter.local.hw.backendAuto')}</option>
        {backends.map((backend) => <option key={backend.backend} value={backend.backend}>
          {backend.backend}{backend.probe === 'unusable' ? ` (${t('aiCenter.local.hw.probe.unusable')})` : ''}
        </option>)}
      </select>
    </label>}
    {backends.length > 0 && <ul className="flex flex-col divide-y text-xs" style={{ borderColor: 'var(--aic-line)' }}>
      {backends.map((backend) => <BackendRow key={backend.backend} backend={backend} osTooOld={osTooOld} />)}
    </ul>}
  </div>
}

function BackendRow({ backend, osTooOld }: { backend: BackendStatus; osTooOld: boolean }) {
  const { t, locale } = useI18n()
  const tone = backend.probe === 'usable' ? 'ok' : backend.probe === 'unusable' ? 'error' : 'muted'
  return <li className="flex flex-col gap-0.5 py-2" style={{ borderColor: 'var(--aic-line)' }} data-testid="local-hardware-backend" data-backend={backend.backend} data-probe={backend.probe}>
    <p className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
      <span className="aic-id font-medium">{backend.backend}</span>
      <span className="flex items-center gap-1.5"><span className="aic-dot" data-tone={tone} />{t(`aiCenter.local.hw.probe.${backend.probe}`)}</span>
      <span style={muted}>· {t(`aiCenter.local.hw.build.${backend.build_state}`)}</span>
      {backend.build_state !== 'ready' && (backend.download_bytes ?? 0) > 0 && <span style={muted} data-testid="local-hardware-backend-size">
        · {t('aiCenter.local.hw.build.size', undefined, { size: formatBytes(backend.download_bytes!, locale) })}
      </span>}
      {backend.engine_devices?.length ? <span className="aic-id" style={muted}>· {backend.engine_devices.join(', ')}</span> : null}
    </p>
    {backend.unavailable
      ? <p className="aic-ink-error break-words" data-testid="local-hardware-backend-package">{unavailableText({ unavailable: backend.unavailable, requires: backend.requires }, t)}</p>
      : backend.probe === 'unusable' && !osTooOld && <>
        {backend.reason && <p className="break-words">{backend.reason}</p>}
        {ADVICE.has(backend.backend) && <p style={muted}>{t(`aiCenter.local.hw.advice.${backend.backend}`)}</p>}
      </>}
    {backend.build_state === 'failed' && backend.probe !== 'unusable' && backend.reason && <p className="aic-ink-error break-words">{backend.reason}</p>}
  </li>
}
