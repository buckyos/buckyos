/* The mock runtime's main Agent: the control panel mock has no `user.main_agent.*`, so the choice lives here. */

import type { AgentEntity, MainAgentChoice } from '../datamodel/types'

const chosen = new Map<string, string>()

function counts(agent: AgentEntity): boolean {
  return agent.install?.state !== 'failed' && agent.install?.state !== 'removed'
}

export function mockMainAgentOf(ownerUserId: string, agents: AgentEntity[]): MainAgentChoice {
  const own = agents.filter((agent) => agent.ownerUserId === ownerUserId && counts(agent))
  const pick = chosen.get(ownerUserId)
  if (pick && own.some((agent) => agent.id === pick)) return { agentId: pick, explicit: true }
  const first = [...own].sort((a, b) => (a.install?.created_at ?? 0) - (b.install?.created_at ?? 0) || a.id.localeCompare(b.id))[0]
  return { agentId: first?.id ?? null, explicit: false }
}

export function mockSetMainAgent(ownerUserId: string, agentId: string | null, agents: AgentEntity[]): MainAgentChoice {
  if (agentId === null) chosen.delete(ownerUserId)
  else if (agents.some((agent) => agent.id === agentId && agent.ownerUserId === ownerUserId && counts(agent))) chosen.set(ownerUserId, agentId)
  else throw new Error(`agent_not_found: ${agentId}`)
  return mockMainAgentOf(ownerUserId, agents)
}

export function mockMainAgents(agents: AgentEntity[]): Record<string, MainAgentChoice> {
  const owners = [...new Set(agents.map((agent) => agent.ownerUserId))]
  return Object.fromEntries(owners.map((owner) => [owner, mockMainAgentOf(owner, agents)]))
}
