import { useState } from 'react'
import useSWR from 'swr'
import { fetchAgentRuntimeDirectory, fetchExecutorDevices, type ExecutorDevice } from '../../../../api/user_mgr'
import type { Json } from '../../api/types'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'

type Binding = Record<string, Json>
type Profile = { ops: string[]; env: Record<string, string> }
type Choice = { fields: Binding; isolated?: boolean; repos?: string[] }

async function devices(agent: string, workspace: string) {
  const choices: Choice[] = []
  const directory = await fetchAgentRuntimeDirectory(agent)
  const offers = directory.data?.runtimes.filter((r) => r.assigned && r.enabled && !r.closed && !r.withdrawn) ?? []
  const list = offers.some((r) => r.executor_id) ? (await fetchExecutorDevices()).data?.devices : []
  for (const r of offers) {
    const fields: Binding = { runtime_id: r.runtime_id, name: r.name || r.runtime_id }
    if (r.kind === 'node' && r.node_did) {
      choices.push({ fields: { ...fields, node_did: r.node_did } })
    } else if (r.executor_id) {
      fields.executor_id = r.executor_id
      const row = list?.find(({ device }) => device.executor_id === r.executor_id)
      const device: (ExecutorDevice & { profiles?: Record<string, Profile> }) | undefined = row?.device
      const os = row?.online?.capabilities?.platform
      if (os && ['linux', 'macos', 'windows'].includes(os)) fields.os = os
      if (!device?.profiles) choices.push({ fields })
      for (const [id, profile] of Object.entries(device?.profiles ?? {})) {
        const env = profile.env
        if (!profile.ops.includes('aiws_job') || !env?.AIWS_WORKSPACES?.split(',').some((v) => v.trim() === workspace)) continue
        const repos = env.AIWS_REPOS?.split(',').map((s) => s.trim().toLowerCase()).filter(Boolean)
        if (repos?.length) choices.push({ fields: { ...fields, profile_id: id }, isolated: env.AIWS_ISOLATED === '1', repos })
      }
    }
  }
  return choices
}

const entries = (text: string) => text.split('\n').map((s) => s.trim()).filter(Boolean)
const validRepo = (repo: string) => /^[a-z0-9][a-z0-9-]{0,38}\/[a-z0-9_][a-z0-9._-]{0,99}$/i.test(repo) && !repo.includes('..') && !repo.endsWith('.')

export function DeviceBinding({ agent, kind, binding, change }: {
  agent: string; kind: 'github' | 'coding'; binding: Binding; change: (next: Binding) => void
}) {
  const { t } = useAiwsText()
  const { workspaceId, principal } = useStore().session
  const { data = [] } = useSWR(agent ? ['aiws-devices', principal, workspaceId, agent] : null, () => devices(agent, workspaceId), { shouldRetryOnError: false })
  const coding = kind === 'coding'
  const choices = data.filter((d) => (!coding || d.fields.executor_id) && (d.isolated === undefined || d.isolated === coding))
  const target = !coding && 'node_did' in binding ? 'node_did' : 'executor_id'
  const [draft, setDraft] = useState('')
  const repos = Array.isArray(binding.repos) ? binding.repos.map(String) : []
  const current = choices.findIndex(({ fields }) => fields.runtime_id === binding.runtime_id && !!fields[target] && fields[target] === binding[target] &&
    (!fields.profile_id || fields.profile_id === binding.profile_id))
  const allowed = choices[current]?.repos
  const error = !repos.length || repos.length > 50 || !repos.every(validRepo) ? t('aiworkspace.devicerun.binding.repos')
    : allowed && repos.some((repo) => !allowed.includes(repo.toLowerCase())) ? t('aiworkspace.devicerun.binding.outside') : ''
  const field = (key: string, label: string, required = true) => {
    const value = String(binding[key] ?? '')
    const invalid = key === 'account' && /^(root|administrator|system)$/i.test(value.trim())
    return (
      <label className="aiws-dr-param">
        <span>{label}{required && ' *'}</span>
        <input data-field={key} required={required} maxLength={key === 'profile_id' ? 64 : 256}
          pattern={key === 'profile_id' ? '[a-z0-9_\\-]+' : '\\S(.*\\S)?'} value={value}
          ref={(el) => { el?.setCustomValidity(invalid ? t('aiworkspace.devicerun.binding.privileged') : '') }}
          onChange={(e) => {
            const next = { ...binding }
            if (!required && !e.target.value) delete next[key]
            else next[key] = e.target.value
            if (coding && required) next.isolated = false
            change(next)
          }} />
      </label>
    )
  }
  return (
    <>
      {choices.length > 0 && (
        <label className="aiws-dr-param">
          <span>{t('aiworkspace.devicerun.binding.device')}</span>
          <select data-field="device" value={current} onChange={(e) => {
            const selected = choices[Number(e.target.value)]
            change({ repos, isolated: false, account: binding.account ?? '', ...selected?.fields })
          }}>
            <option value={-1}>{t('aiworkspace.devicerun.binding.manual')}</option>
            {choices.map(({ fields }, i) => <option key={i} value={i}>{[fields.name !== fields.runtime_id && fields.name, fields.profile_id, fields.runtime_id].filter(Boolean).join(' · ')}</option>)}
          </select>
        </label>
      )}
      <div className="aiws-dr-fields">
        {field('account', t('aiworkspace.devicerun.binding.account'))}
        <label className="aiws-dr-param">
          <span>{t('aiworkspace.devicerun.binding.repos')} *</span>
          <textarea required data-field="repos" rows={2} value={entries(draft).join('\n') === repos.join('\n') ? draft : repos.join('\n')}
            ref={(el) => { el?.setCustomValidity(error) }}
            onChange={(e) => { setDraft(e.target.value); change({ ...binding, repos: entries(e.target.value) }) }} />
        </label>
      </div>
      {current < 0 || !choices[current].fields.profile_id ? (
        <>
          <div className="aiws-muted">{t('aiworkspace.devicerun.binding.manualHint', { workspace: workspaceId })}</div>
          <div className="aiws-dr-fields">
            {field('runtime_id', t('aiworkspace.devicerun.binding.runtime_id'))}
            {field('profile_id', t('aiworkspace.devicerun.binding.profile_id'))}
            {!coding && (
              <label className="aiws-dr-param">
                <span>{t('aiworkspace.devicerun.binding.target')}</span>
                <select data-field="target" value={target} onChange={(e) => {
                  const next = { ...binding, [e.target.value]: '' }
                  delete next[target]
                  change(next)
                }}>
                  <option value="executor_id">Agent daemon</option>
                  <option value="node_did">OOD</option>
                </select>
              </label>
            )}
            {field(target, target === 'node_did' ? t('aiworkspace.devicerun.binding.node_did') : t('aiworkspace.devicerun.binding.executor_id'))}
          </div>
        </>
      ) : null}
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
              <option value="linux">Linux</option><option value="macos">macOS</option><option value="windows">Windows</option>
            </select>
          </label>
        </div>
      </details>
      {coding ? (
        <label className="aiws-dr-check">
          <input type="checkbox" required data-field="isolated" checked={binding.isolated === true} onChange={(e) => change({ ...binding, isolated: e.target.checked })} />
          {t('aiworkspace.devicerun.binding.isolated')}
        </label>
      ) : <div className="aiws-muted">{t('aiworkspace.devicerun.binding.github')}</div>}
    </>
  )
}
