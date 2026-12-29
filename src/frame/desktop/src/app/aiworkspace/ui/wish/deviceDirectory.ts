import useSWR from 'swr'
import { type AgentRuntimeOffer, type ExecutorDevice, fetchAgentDetail, fetchAgentRuntimeDirectory, fetchExecutorDevices } from '../../../../api/user_mgr'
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
  builtin: boolean
  connector: {
    type: string; executor_id?: string; node_did?: string; profile_id?: string
    aliases?: string[]; computer?: { endpoint: string; node_did: string; profile_id: string }
  }
  grant?: { roots?: string[]; ops?: string[]; expires_at_ms?: number }
  caps?: { os?: string }
}

function platform(value?: string) {
  const os = value === 'apple' || value === 'darwin' ? 'macos' : value
  return os && ['linux', 'macos', 'windows'].includes(os) ? { os } : {}
}

function active(r: AgentRuntime) {
  return r.enabled && r.lifecycle === 'active' && r.availability !== 'permission_denied' &&
    (!r.grant?.expires_at_ms || r.grant.expires_at_ms > Date.now())
}

function assigned(r: AgentRuntimeOffer) {
  return r.assigned && r.enabled && !r.closed && !r.withdrawn && !r.in_use_by
}

function permitsWorkspace(p: NonNullable<ExecutorDevice['profiles']>[string], workspace: string) {
  return p.ops?.includes('aiws_job') && p.env?.AIWS_WORKSPACES?.split(',').some((s) => s.trim() === workspace)
}

function nodeAlias(r: AgentRuntime, ownerProfile: string) {
  const { aliases, computer } = r.connector
  if (r.runtime_id !== 'private' || !r.builtin || !active(r) || r.availability !== 'available' ||
    aliases?.length !== 1 || !computer?.endpoint?.trim() || !computer.node_did || !ownerProfile ||
    computer.profile_id !== ownerProfile) return
  return { runtime_id: aliases[0], node_did: computer.node_did, profile_id: ownerProfile }
}

function nodeChoice(fields: DeviceChoice['fields'], isDefault: boolean, offer?: AgentRuntimeOffer, record?: AgentRuntime): DeviceChoice {
  const profile = offer?.aiws_profiles?.find((p) => p.profile_id === fields.profile_id)
  const missingGrant = offer?.aiws_profiles !== undefined ? !profile :
    !!record?.grant?.ops?.length && !record.grant.ops.includes('aiws_job')
  return {
    fields, default: isDefault, missingGrant, workdir_root: profile?.workdir_roots[0],
    account: accountHint(profile?.workdir_roots ?? record?.grant?.roots ?? offer?.workdir_roots),
    isolated: profile?.isolated, repos: profile?.repos.map((s) => s.toLowerCase()),
  }
}

async function discover(agent: string, did: string, workspace: string) {
  const [{ data: directory }, nodeProfile, records] = await Promise.all([
    fetchAgentRuntimeDirectory(agent, workspace), nodeProfileId(did),
    agentCall<AgentRuntime[]>(agent, 'runtimes.list', {}).catch(() => []),
  ])
  const runtimes = Array.isArray(records) ? records : []
  const native = runtimes.find((r) => r.connector?.type === 'native' && r.runtime_id === 'private')
  const alias = native && nodeAlias(native, nodeProfile)
  const choices: DeviceChoice[] = []
  const offers = directory?.runtimes.filter(assigned) ?? []
  const devices = offers.some((r) => r.executor_id) ? (await fetchExecutorDevices()).data?.devices : []
  const settings = devices?.some(({ device }) => Object.keys(device.profiles ?? {}).length > 1)
    ? (await fetchAgentDetail(agent)).data?.settings.runtimes : undefined
  for (const r of offers) {
    const common = { default: directory?.default_runtime_id === r.runtime_id, account: accountHint(r.workdir_roots) }
    const base = { runtime_id: r.runtime_id, name: r.name || r.runtime_id }
    if (r.kind === 'node' && r.node_did) {
      const record = runtimes.find((item) => item.runtime_id === r.runtime_id)
      if (native?.connector.aliases?.includes(r.runtime_id) && alias?.node_did !== r.node_did) continue
      if (record && (!active(record) || record.connector?.type !== 'node_executor' ||
        record.connector.node_did !== r.node_did || record.connector.executor_id)) continue
      const fields = { ...base, ...platform(r.os), node_did: r.node_did, profile_id: record?.connector.profile_id || nodeProfile }
      const baseChoice = nodeChoice(fields, common.default, r, record)
      const setup = r.node_id && (!record || (record.builtin && fields.profile_id === nodeProfile)) ? r.aiws_setup : undefined
      if (!setup?.length || !baseChoice.missingGrant) choices.push(baseChoice)
      for (const entry of setup ?? []) {
        const kind = entry.kind ?? (entry.isolated ? 'coding' : 'github')
        if (baseChoice.isolated === (kind === 'coding') && !baseChoice.missingGrant && !entry.repos.length) continue
        choices.push({
          fields: { ...fields, profile_id: entry.profile_id }, default: common.default,
          isolated: entry.isolated, account: entry.account, missingGrant: !entry.repos.length,
          workdir_root: entry.workdir_root, legacy: entry.legacy,
          repos: entry.repos.length ? entry.repos.map((s) => s.toLowerCase()) : undefined,
          setup: { node_id: r.node_id!, agent_id: agent, kind, manage: entry.manage, needs_registration: entry.needs_registration },
        })
      }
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
      if (!id || !profile || !env || !permitsWorkspace(profile, workspace)) continue
      const repos = env.AIWS_REPOS?.split(',').map((s) => s.trim().toLowerCase()).filter(Boolean)
      if (repos?.length) choices.push({
        ...common, fields: { ...fields, profile_id: id }, isolated: env.AIWS_ISOLATED === '1', repos,
        workdir_root: profile.workdir_roots?.[0],
      })
    }
  }
  if (native && alias && !directory?.runtimes.some((r) => r.runtime_id === alias.runtime_id || r.node_did === alias.node_did)) {
    choices.push(nodeChoice({ ...alias, name: native.name || alias.runtime_id, ...platform(native.caps?.os) }, native.default))
  }
  for (const r of runtimes) {
    const c = r.connector
    if (c?.type !== 'node_executor' || !active(r) || Boolean(c.node_did) === Boolean(c.executor_id)) continue
    if (directory?.runtimes.some((offer) => offer.runtime_id === r.runtime_id)) continue
    const base = { runtime_id: r.runtime_id, name: r.name || r.runtime_id, ...platform(r.caps?.os) }
    if (c.node_did) {
      const node = offers.find((offer) => offer.node_did === c.node_did)
      if (!node && directory?.runtimes.some((offer) => offer.node_did === c.node_did)) continue
      const fields = { ...base, node_did: c.node_did, profile_id: c.profile_id || nodeProfile }
      if (choices.some((d) => d.fields.node_did === c.node_did && d.fields.profile_id === fields.profile_id)) continue
      const choice = nodeChoice(fields, r.default, node, r)
      if (!choice.missingGrant || r.builtin) choices.push(choice)
    } else if (!offers.length && !directory?.runtimes.some((offer) => offer.executor_id === c.executor_id)) {
      if (r.grant?.ops?.length && !r.grant.ops.includes('aiws_job')) continue
      choices.push({
        fields: { ...base, executor_id: c.executor_id, profile_id: c.profile_id || '' },
        account: accountHint(r.grant?.roots), default: r.default,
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

export function useDeviceRoots(agent: string | undefined, includeExecutors: boolean) {
  const { workspaceId, principal } = useStore().session
  return useSWR(agent ? ['aiws-device-roots', principal, workspaceId, agent, includeExecutors] : null, async () => {
    const [{ data }, devices] = await Promise.all([
      fetchAgentRuntimeDirectory(agent, workspaceId),
      includeExecutors ? fetchExecutorDevices() : undefined,
    ])
    const roots: (Pick<DeviceChoice, 'workdir_root' | 'legacy'> & Omit<DeviceChoice['fields'], 'name'>)[] = []
    for (const r of data?.runtimes ?? []) {
      if (!assigned(r)) continue
      const { runtime_id, node_did, executor_id } = r
      if (node_did) {
        for (const s of r.aiws_setup ?? []) {
          if (s.repos.length && s.workdir_root) roots.push({ ...s, node_did, runtime_id })
        }
        for (const p of r.aiws_profiles ?? []) {
          roots.push({ runtime_id, node_did, profile_id: p.profile_id, workdir_root: p.workdir_roots[0] })
        }
      } else if (executor_id) {
        const device = devices?.data?.devices.find((row) => row.device.executor_id === executor_id)?.device
        for (const [profile_id, p] of Object.entries(device?.profiles ?? {})) {
          if (permitsWorkspace(p, workspaceId)) {
            roots.push({ runtime_id, executor_id, profile_id, workdir_root: p.workdir_roots?.[0] })
          }
        }
      }
    }
    return roots
  }, { shouldRetryOnError: false, revalidateOnFocus: false, dedupingInterval: 0 })
}
