import { buckyos, RPCError } from 'buckyos'
import { shellChannel } from '../../api/channel'
import { isMockRuntime } from '../../runtime'
import { callControlPanel } from '@buckyos/desktop-shared/controlPanel/call'

export interface Target {
  device_id: string
  kind: 'local' | 'remote'
  name: string
}

export interface Device extends Target {
  os: string
  reason?: string | null
}

export interface Tab extends Target {
  id: string
  title: string
  pending_close: boolean
}

export interface Layout {
  revision: number
  selected: string | null
  tabs: Tab[]
}

export interface Command {
  id: string
  state: 'running' | 'completed' | 'failed' | 'unknown' | 'expired'
  command?: string
  stdout?: string
  stderr?: string
  exit_code?: number | null
  unchanged?: boolean
  truncated?: boolean
}

export interface Frame {
  state: 'running' | 'exited' | 'lost' | 'failed' | 'blocked' | 'offline' | 'pending_close' | 'removed'
  reason?: string | null
  lease?: string | null
  revision: number
  cols?: number
  rows?: number
  reset?: boolean
  data?: string
  cursor?: number
  truncated?: boolean
  exit_code?: number | null
  exit_time?: number
  commands?: Command[]
}

export function terminalId(): string {
  if (crypto.randomUUID) return crypto.randomUUID()
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6] & 15) | 64
  bytes[8] = (bytes[8] & 63) | 128
  const hex = Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('')
  return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join('-')
}

export class TerminalError extends Error {}

export function reason(error: unknown) {
  if (error instanceof TerminalError) return error.message
  if (error instanceof RPCError) {
    const status = (error.data as { status?: number } | undefined)?.status
    if (status === 401 || status === 403 || ['access_denied', 'unauthenticated', 'permission_denied'].includes(error.code ?? '')) return 'forbidden'
  }
  return 'disconnected'
}

export async function request<T>(method: string, params: Record<string, unknown>): Promise<T> {
  if (isMockRuntime()) throw new TerminalError('mock')
  let timeout: number | undefined
  try {
    const result = await Promise.race([
      callControlPanel<T & { error?: string }>(shellChannel, 'terminal.' + method, params),
      new Promise<never>((_, reject) => { timeout = window.setTimeout(() => reject(new TerminalError('disconnected')), 10000) }),
    ])
    if (result.error) throw new TerminalError(result.error)
    return result
  } finally {
    window.clearTimeout(timeout)
  }
}

export async function leavePage(client_id: string) {
  if (isMockRuntime()) return
  const token = buckyos.getServiceRpcClient('control-panel').getSessionToken()
  const client = new buckyos.kRPCClient(buckyos.getZoneServiceURL('control-panel'), token, null, {
    fetcher: (input, options) => fetch(input, { ...options, keepalive: true }),
  })
  await client.call('terminal.detach', { client_id })
}
