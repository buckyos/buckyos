import useSWR from 'swr'
import { fetchAgentDetail, fetchAgentRuntimeDirectory, fetchExecutorDevices } from '../../../../api/user_mgr'
import { agentCall } from '../../api/transport'
import { useStore } from '../../state/hooks'
import { accountHint, type DeviceChoice, nodeProfileId } from './commandGrants'

interface AgentRuntime {
  runtime_id: string
  name: string
  lifecycle: string
  enabled: boolean
  default: boolean
  availability: string
  connector: { type: string; executor_id?: string; node_did?: string; profile_id?: string }
  grant?: { roots?: string[]; ops?: string[]; expires_at_ms?: number }
  caps?: { os?: string }
}

function platform(value?: string) {
  const os = value === 'apple' || value === 'darwin' ? 'macos' : value
  return os && ['linux', 'macos', 'windows'].includes(os) ? { os } : {}
}

async function discover(agent: string, did: string, workspace: string) {
  const [{ data: directory }, nodeProfile] = await Promise.all([fetchAgentRuntimeDirectory(agent), nodeProfileId(did)])
  const choices: DeviceChoice[] = []
  const offers = directory?.runtimes.filter((r) => r.assigned && r.enabled && !r.closed && !r.withdrawn && !r.in_use_by) ?? []
  const devices = offers.some((r) => r.executor_id) ? (await fetchExecutorDevices()).data?.devices : []
  const settings = devices?.some(({ device }) => Object.keys(device.profiles ?? {}).length > 1)
    ? (await fetchAgentDetail(agent)).data?.settings.runtimes : undefined
  const records = !offers.length || !devices ? await agentCall<AgentRuntime[]>(agent, 'runtimes.list', {}).catch(() => []) : []
  const runtimes = Array.isArray(records) ? records : []
  for (const r of offers) {
    const common = { default: directory?.default_runtime_id === r.runtime_id, account: accountHint(r.workdir_roots) }
    const base = { runtime_id: r.runtime_id, name: r.name || r.runtime_id }
    if (r.kind === 'node' && r.node_did) {
      if (directory?.agent_service?.mode === 'native' && directory.agent_service.node_id === r.node_id) continue
      choices.push({ ...common, fields: { ...base, ...platform(r.os), node_did: r.node_did, profile_id: nodeProfile }, isolated: false })
    } else if (r.executor_id) {
      const row = devices?.find(({ device }) => device.executor_id === r.executor_id)
      const profiles = row?.device.profiles
      const target = settings?.[r.runtime_id]?.target
      const ids = Object.keys(profiles ?? {})
      const id = ids.length === 1 ? ids[0] : target?.kind === 'executor' && target.executor_id === r.executor_id ? target.profile_id : null
      const fields = { ...base, executor_id: r.executor_id, ...platform(row?.online?.capabilities?.platform) }
      if (!profiles) {
        const connector = runtimes.find((record) => record.runtime_id === r.runtime_id && record.connector?.executor_id === r.executor_id)?.connector
        choices.push({ ...common, fields: { ...fields, profile_id: connector?.profile_id || '' } })
        continue
      }
      const profile = id ? profiles[id] : undefined
      const env = profile?.env
      if (!id || !profile?.ops?.includes('aiws_job') || !env?.AIWS_WORKSPACES?.split(',').some((v) => v.trim() === workspace)) continue
      const repos = env.AIWS_REPOS?.split(',').map((s) => s.trim().toLowerCase()).filter(Boolean)
      if (repos?.length) choices.push({ ...common, fields: { ...fields, profile_id: id }, isolated: env.AIWS_ISOLATED === '1', repos })
    }
  }
  if (!offers.length) {
    for (const r of runtimes) {
      const c = r.connector
      if (c?.type !== 'node_executor' || !r.enabled || r.lifecycle !== 'active' || r.availability === 'permission_denied') continue
      if (r.grant?.ops?.length && !r.grant.ops.includes('aiws_job')) continue
      if (r.grant?.expires_at_ms && r.grant.expires_at_ms <= Date.now()) continue
      if (directory?.runtimes.some((offer) => offer.runtime_id === r.runtime_id || (c.node_did && c.node_did === offer.node_did) || (c.executor_id && c.executor_id === offer.executor_id))) continue
      if (Boolean(c.node_did) === Boolean(c.executor_id)) continue
      const target = c.node_did ? { node_did: c.node_did } : { executor_id: c.executor_id! }
      choices.push({
        fields: { runtime_id: r.runtime_id, name: r.name || r.runtime_id, ...target, profile_id: c.profile_id || (c.node_did ? nodeProfile : ''), ...platform(r.caps?.os) },
        account: accountHint(r.grant?.roots), default: r.default, isolated: c.node_did ? false : undefined,
      })
    }
  }
  return { choices, nodeProfile }
}

export function useDeviceDirectory(agent: string, did: string) {
  const { workspaceId, principal } = useStore().session
  return useSWR(agent ? ['aiws-devices', principal, workspaceId, agent, did] : null, () => discover(agent, did, workspaceId), {
    shouldRetryOnError: false, revalidateOnFocus: false, revalidateOnReconnect: false, dedupingInterval: 0,
  })
}
