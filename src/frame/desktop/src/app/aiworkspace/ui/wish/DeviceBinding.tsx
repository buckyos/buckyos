import { useState } from 'react'
import { systemOpenAppUrl } from 'buckyos/open-app'
import { setNodeAiwsJob } from '../../../../api/user_mgr'
import { workspaceAppId } from '@buckyos/desktop-shared/workspaceApps'
import { useI18n } from '../../../../i18n/provider'
import { openSettings } from '../../../settings/launch'
import { AGENT_RUNTIMES_SETTINGS_PAGE } from '../../../settings/components/layout/navigation'
import type { Json } from '../../api/types'
import { onWorkspaceHost, zoneOrigin } from '../../links'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { type DeviceChoice, deviceKey, deviceOptions, missingRepositories, selectedDevice } from './commandGrants'
import { useDeviceDirectory } from './deviceDirectory'

type Binding = Record<string, Json>
type Props = { kind: 'github' | 'coding'; binding: Binding; change: (next: Binding) => void }
const entries = (text: string) => text.split('\n').map((s) => s.trim()).filter(Boolean)
const platforms: Record<string, string> = { linux: 'Linux', macos: 'macOS', windows: 'Windows' }
const validRepo = (repo: string) => /^[a-z0-9][a-z0-9-]{0,38}\/[a-z0-9_][a-z0-9._-]{0,99}$/i.test(repo) && !repo.includes('..') && !repo.endsWith('.')

export function DeviceScope({ binding, change, managed }: Pick<Props, 'binding' | 'change'> & { managed?: boolean }) {
  const { t } = useAiwsText()
  const [draft, setDraft] = useState('')
  const repos = Array.isArray(binding.repos) ? binding.repos.map(String) : []
  const account = String(binding.account ?? '')
  const invalid = /^(root|administrator|system)$/i.test(account.trim())
  return (
    <div className="aiws-dr-fields">
      {!managed && <label className="aiws-dr-param">
        <span>{t('aiworkspace.devicerun.binding.account')} *</span>
        <input required data-field="account" maxLength={256} pattern="\S(.*\S)?" value={account}
          ref={(el) => { el?.setCustomValidity(invalid ? t('aiworkspace.devicerun.binding.privileged') : '') }}
          onChange={(e) => change({ ...binding, account: e.target.value })} />
      </label>}
      <label className="aiws-dr-param">
        <span>{t('aiworkspace.devicerun.binding.repos')} *</span>
        <textarea required data-field="repos" rows={Math.min(3, Math.max(1, repos.length))}
          value={entries(draft).join('\n') === repos.join('\n') ? draft : repos.join('\n')}
          ref={(el) => { el?.setCustomValidity(repos.length && repos.length <= 50 && repos.every(validRepo) ? '' : t('aiworkspace.devicerun.binding.repos')) }}
          onChange={(e) => { setDraft(e.target.value); change({ ...binding, repos: entries(e.target.value) }) }} />
      </label>
    </div>
  )
}

export function DeviceRoot({ device }: { device?: Pick<DeviceChoice, 'workdir_root' | 'legacy'> }) {
  const { t } = useAiwsText()
  if (!device?.workdir_root) return null
  return <div className="aiws-dr-value" data-testid="aiws-device-root">
    {t(device.legacy ? 'aiworkspace.devicerun.binding.legacyRoot' : 'aiworkspace.devicerun.binding.workdirRoot')}{' '}
    <code>{device.workdir_root}</code>
  </div>
}

function NodeAccess({ device, binding, refresh }: {
  device: DeviceChoice; binding: Binding; refresh: () => Promise<unknown>
}) {
  const { t } = useAiwsText()
  const { workspaceId } = useStore().session
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState(false)
  const { setup, account, isolated, fields, missingGrant } = device
  if (!setup || !account || !fields.node_did) return null
  const requested = Array.isArray(binding.repos) ? binding.repos.map(String) : []
  const repos = device.repos ?? requested
  const additions = missingRepositories(requested, repos)
  const proposed = [...repos, ...additions]
  const valid = proposed.length > 0 && proposed.length <= 50 && proposed.every(validRepo)
  const mismatch = binding.account !== account || binding.isolated !== isolated
  const review = !!(missingGrant || additions.length || setup.needs_registration)
  const update = async (action: 'grant' | 'extend' | 'register' | 'revoke') => {
    if (!fields.node_did || busy) return
    const enabled = action !== 'revoke'
    setBusy(true)
    setFailed(false)
    try {
      const { data, error } = await setNodeAiwsJob({
        agent_id: setup.agent_id, node_id: setup.node_id, node_did: fields.node_did,
        runtime_id: fields.runtime_id, profile_id: fields.profile_id, workspace_id: workspaceId,
        kind: setup.kind, account, repos: action === 'extend' ? proposed : repos, isolated: !!isolated, enabled,
        ...(device.workdir_root && { expected_root: device.workdir_root }),
        ...((action === 'extend' || action === 'register') && { previous_repos: repos }),
      })
      if (error || data?.enabled !== enabled) throw new Error()
      await refresh()
    } catch {
      setFailed(true)
    } finally {
      setBusy(false)
    }
  }
  return <>
    {mismatch && <span className="aiws-warning">{t('aiworkspace.devicerun.binding.nodeChanged')}</span>}
    {!missingGrant && <div className="aiws-muted">{t('aiworkspace.devicerun.binding.nodeSaved')}</div>}
    {setup.manage && <details open={review} key={String(review)} className={review ? 'aiws-warning' : ''} data-testid="aiws-node-access">
      <summary>{t('aiworkspace.devicerun.binding.nodeReview')}</summary>
      <div>{t('aiworkspace.devicerun.binding.nodeScope', {
        agent: setup.agent_id, node: setup.node_id, workspace: workspaceId, repos: repos.join(', '),
      })}</div>
      {(missingGrant || !!additions.length) && <div>{t('aiworkspace.devicerun.binding.nodeHintGrant')}</div>}
      {setup.needs_registration && <div>
        <button type="button" disabled={busy || mismatch} data-testid="aiws-node-register"
          onClick={() => void update('register')}>{t('aiworkspace.devicerun.binding.registerRoot')}</button>
      </div>}
      {additions.length > 0 && <div>
        <button type="button" className="is-primary" disabled={busy || !valid || mismatch} data-testid="aiws-node-extend"
          onClick={() => void update('extend')}>{t('aiworkspace.devicerun.binding.extendNode', { repos: additions.join(', ') })}</button>
      </div>}
      <button type="button" className={missingGrant ? 'is-primary' : ''} disabled={busy || (missingGrant && (!valid || mismatch))}
        onClick={() => void update(missingGrant ? 'grant' : 'revoke')}>{t(missingGrant ? 'aiworkspace.devicerun.binding.nodeAllow' : 'aiworkspace.devicerun.binding.nodeRevoke')}</button>
      {failed && <span role="alert">{t('aiworkspace.devicerun.binding.nodeFailure')}</span>}
      {failed && <button type="button" className="aiws-link" disabled={busy} onClick={() => void refresh()}>{t('aiworkspace.common.refresh')}</button>}
    </details>}
  </>
}

function openRuntimes() {
  if (onWorkspaceHost()) window.open(`${zoneOrigin()}/?settings=${AGENT_RUNTIMES_SETTINGS_PAGE}`, '_blank', 'noopener')
  else void openSettings(AGENT_RUNTIMES_SETTINGS_PAGE)
}

export function AdvancedDeviceBinding({ agent, did, ...props }: Props & { agent: string; did: string }) {
  const directory = useDeviceDirectory(agent, did)
  return <DeviceBinding {...props} directory={directory} />
}

export function DeviceBinding({ kind, binding, change, directory, shared }: Props & {
  directory: ReturnType<typeof useDeviceDirectory>
  shared?: { override: boolean; toggle: (on: boolean) => void }
}) {
  const { t } = useAiwsText()
  const { t: desktopText } = useI18n()
  const { workspaceId } = useStore().session
  const coding = kind === 'coding'
  const target = 'node_did' in binding ? 'node_did' : 'executor_id'
  const repos = Array.isArray(binding.repos) ? binding.repos.map(String) : []
  const { options, matching } = deviceOptions(directory.data?.choices ?? [], coding, repos)
  const current = selectedDevice(options, binding)
  const allowed = current?.repos
  const outside = allowed && repos.some((repo) => !allowed.includes(repo.toLowerCase()))
  const missing = current?.setup && current.missingGrant ? t('aiworkspace.devicerun.binding.nodeReview')
    : current?.missingGrant ? t('aiworkspace.devicerun.binding.nodeMissing', { workspace: workspaceId }) : ''
  const mismatch = current?.setup && (current.account !== binding.account || current.isolated !== binding.isolated) ? t('aiworkspace.devicerun.binding.nodeChanged') : ''
  const desktop = onWorkspaceHost() && current?.fields.node_did && missing && workspaceAppId(workspaceId)
  const manual = !current && binding.runtime_id !== undefined
  const scope = { account: binding.account ?? '', repos }
  const reset = (fields: Binding) => change({ ...scope, isolated: false, ...fields })
  const manualFields = (node: boolean): Binding => node
    ? { runtime_id: '', node_did: '', profile_id: directory.data?.nodeProfile ?? '' }
    : { runtime_id: '', executor_id: '', profile_id: '' }
  const field = (key: string, label: string, required = true) => (
    <label className="aiws-dr-param">
      <span>{label}{required && ' *'}</span>
      <input data-field={key} required={required} maxLength={key === 'profile_id' ? 64 : 256}
        pattern={key === 'profile_id' ? '[a-z0-9_\\-]+' : '\\S(.*\\S)?'} value={String(binding[key] ?? '')}
        onChange={(e) => {
          const next = { ...binding }
          if (!required && !e.target.value) delete next[key]
          else next[key] = e.target.value
          if (coding && required) next.isolated = false
          if (key === 'executor_id' && (!next.runtime_id || next.runtime_id === 'exec-' + binding.executor_id)) next.runtime_id = e.target.value ? 'exec-' + e.target.value : ''
          change(next)
        }} />
    </label>
  )
  return (
    <>
      <div className="aiws-dr-picker">
        <label className="aiws-dr-param">
          <span>{t('aiworkspace.devicerun.binding.device')} *</span>
          <select required data-field="device" disabled={directory.isLoading} value={manual ? 'manual' : current ? deviceKey(current) : ''}
            ref={(el) => { el?.setCustomValidity(outside ? t('aiworkspace.devicerun.binding.outside') : missing || mismatch) }}
            onChange={(e) => {
              const selected = options.find((d) => deviceKey(d) === e.target.value)
              if (!selected) return reset(manualFields(!coding || !!current?.fields.node_did))
              const useHint = selected.setup || (!shared || shared.override) && (!scope.account || scope.account === current?.account)
              reset({ ...selected.fields, account: (useHint && selected.account) || scope.account, isolated: !!selected.setup && !!selected.isolated })
            }}>
            <option disabled value="">{t(directory.isLoading ? 'aiworkspace.devicerun.preparing' : 'aiworkspace.devicerun.choose')}</option>
            {options.map((device) => {
              const { fields } = device
              const { runtime_id, name, os } = fields
              const duplicate = options.some((other) => other.fields !== fields && other.fields.name === name)
              const label = [name, os && name.toLowerCase() !== os && platforms[os], duplicate && (device.setup ? fields.profile_id : runtime_id)].filter(Boolean).join(' · ')
              return <option key={deviceKey(device)} value={deviceKey(device)}>{label}</option>
            })}
            <option value="manual">{t('aiworkspace.devicerun.binding.manual')}</option>
          </select>
        </label>
        {current && <details>
          <summary>{t('aiworkspace.devicerun.binding.deviceDetails')}</summary>
          <div className="aiws-dr-value">{[binding.runtime_id, binding[target], binding.profile_id].filter(Boolean).join(' · ')}</div>
        </details>}
      </div>
      <DeviceRoot device={current} />
      {!manual && !current?.setup && !directory.isLoading && (!options.length || missing) && <div className={missing ? 'aiws-warning' : 'aiws-muted'}>
        {missing || t('aiworkspace.devicerun.binding.noDevice', { workspace: workspaceId })}{' '}
        {desktop && <a href={systemOpenAppUrl(zoneOrigin(), { app: desktop })} target="_blank" rel="noopener">
          {t('aiworkspace.devicerun.binding.nodeDesktop')}
        </a>}{' '}
        {!missing && <button type="button" className="aiws-link" onClick={openRuntimes}>{desktopText('settings.nav.agentRuntimes')}</button>}{' '}
        <button type="button" className="aiws-link" disabled={directory.isValidating} onClick={() => void directory.mutate()}>{t('aiworkspace.common.refresh')}</button>
      </div>}
      {(outside || (!manual && options.length > 0 && !matching.length)) && <span className="aiws-warning">{t('aiworkspace.devicerun.binding.outside')} {allowed && missingRepositories(repos, allowed).join(', ')}</span>}
      {!manual && !current && matching.length > 1 && <div className="aiws-muted">{t('aiworkspace.devicerun.binding.conflict')}</div>}
      {shared && <label className="aiws-dr-check">
        <input type="checkbox" data-field="override" checked={shared.override} onChange={(e) => shared.toggle(e.target.checked)} />
        {t('aiworkspace.devicerun.binding.override')}
      </label>}
      {(!shared || shared.override) && <DeviceScope managed={!!current?.setup} binding={binding} change={(value) => change({ ...value, isolated: !!current?.setup && !!current.isolated })} />}
      {manual && <>
        <div className="aiws-muted">{t('aiworkspace.devicerun.binding.manualHint', { workspace: workspaceId })}</div>
        <div className="aiws-dr-fields">
          <label className="aiws-dr-param">
            <span>{t('aiworkspace.devicerun.binding.target')}</span>
            <select data-field="target" value={target} onChange={(e) => reset(manualFields(e.target.value === 'node_did'))}>
              <option value="node_did">OOD</option>
              <option value="executor_id">Agent daemon</option>
            </select>
          </label>
          {field(target, target === 'node_did' ? t('aiworkspace.devicerun.binding.node_did') : t('aiworkspace.devicerun.binding.executor_id'))}
          {field('runtime_id', t('aiworkspace.devicerun.binding.runtime_id'))}
          {field('profile_id', t('aiworkspace.devicerun.binding.profile_id'))}
        </div>
        <details>
          <summary>{t('aiworkspace.devicerun.binding.optional')}</summary>
          <div className="aiws-dr-fields">
            {field('name', t('aiworkspace.devicerun.binding.name'), false)}
            <label className="aiws-dr-param">
              <span>{t('aiworkspace.devicerun.binding.os')}</span>
              <select data-field="os" value={String(binding.os ?? '')} onChange={(e) => {
                const next = { ...binding }
                if (e.target.value) next.os = e.target.value
                else delete next.os
                change(next)
              }}>
                <option value="">{t('aiworkspace.devicerun.choose')}</option>
                {Object.entries(platforms).map(([id, name]) => <option key={id} value={id}>{name}</option>)}
              </select>
            </label>
          </div>
        </details>
      </>}
      {current && !current.fields.profile_id && field('profile_id', t('aiworkspace.devicerun.binding.profile_id'))}
      {current?.fields.node_did && !missing && current.isolated === undefined && <div className="aiws-muted">{t('aiworkspace.devicerun.binding.nodeHint', { workspace: workspaceId })}</div>}
      {current?.setup ? (
        coding ? !current.isolated && <span className="aiws-warning">{t('aiworkspace.devicerun.binding.nodeShared')}</span>
          : <div className="aiws-muted">{t('aiworkspace.devicerun.binding.nodeGithub')}</div>
      ) : !missing && (coding ? (
        <label className="aiws-dr-check">
          <input type="checkbox" required data-field="isolated" checked={binding.isolated === true} onChange={(e) => change({ ...binding, isolated: e.target.checked })} />
          {t('aiworkspace.devicerun.binding.isolated')}
        </label>
      ) : <div className="aiws-muted">{t('aiworkspace.devicerun.binding.github')}</div>)}
      {current?.setup && <NodeAccess key={deviceKey(current)} device={current} binding={binding} refresh={() => directory.mutate()} />}
    </>
  )
}
