/* ── The desktop state of the signed-in account (control-panel `/api/desktop`) ──
 *
 * JSON under `users/{user}/desktop/{session}/{state_key}` in SystemConfig. What every device of the user shares is
 * in the well-known `default` session; the desktop of one kind of device is in `phone`, `pad` or `pc`.
 */

import type { ZoneChannel } from '../channel.ts'

export const DESKTOP_SESSION_ID = 'default'
export const DESKTOP_API = '/api/desktop'

export interface DesktopStateRead<T> {
  value: T | null
  /** False when the account never saved this state. */
  exists: boolean
  revision?: string
}

/** A failed `/api/desktop` call; `status` is the HTTP status (0 when the server was not reached). */
export class DesktopApiError extends Error {
  readonly status: number
  readonly data: unknown

  constructor(status: number, message: string, data?: unknown) {
    super(message)
    this.status = status
    this.data = data
  }
}

export class DesktopStateConflict<T> extends DesktopApiError {
  readonly latest: DesktopStateRead<T>

  constructor(latest: DesktopStateRead<T>) {
    super(409, 'conflict')
    this.latest = latest
  }
}

interface StateRecord<T> { value: T | null; exists?: boolean; revision?: unknown }

function stateRead<T>(data: StateRecord<T>): DesktopStateRead<T> {
  return {
    value: data.value ?? null,
    exists: data.exists !== false && data.value !== null,
    ...(typeof data.revision === 'string' ? { revision: data.revision } : {}),
  }
}

export async function sendDesktopApi<T>(channel: ZoneChannel, url: string, init: RequestInit): Promise<T> {
  let response: Response
  try {
    response = await channel.fetch(url, init)
  } catch (error) {
    throw new DesktopApiError(0, error instanceof Error ? error.message : String(error))
  }
  const payload = (await response.json().catch(() => null)) as { ok?: boolean; data?: T; error?: string } | null
  if (!response.ok || !payload?.ok) {
    throw new DesktopApiError(response.status, payload?.error ?? `${url} answered ${response.status}`, payload?.data)
  }
  return payload.data as T
}

export async function readDesktopState<T>(channel: ZoneChannel, stateKey: string, sessionId = DESKTOP_SESSION_ID): Promise<DesktopStateRead<T>> {
  const data = await sendDesktopApi<StateRecord<T>>(channel, DESKTOP_API, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ action: 'state.get', session_id: sessionId, state_key: stateKey }),
  })
  return stateRead(data)
}

/** Writes the whole state, or with `jsonPath` (dot-separated) one field of it, leaving the rest as stored. */
export async function writeDesktopState(channel: ZoneChannel, stateKey: string, value: unknown, jsonPath?: string, sessionId = DESKTOP_SESSION_ID): Promise<void> {
  await sendDesktopApi(channel, DESKTOP_API, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ action: 'state.set', session_id: sessionId, state_key: stateKey, json_path: jsonPath, value }),
    // Finishes even when the page is closing (saved as it is hidden).
    keepalive: true,
  })
}

export async function writeDesktopStateAt<T>(channel: ZoneChannel, sessionId: string, stateKey: string, value: T, revision: string): Promise<DesktopStateRead<T>> {
  try {
    const data = await sendDesktopApi<StateRecord<T>>(channel, DESKTOP_API, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action: 'state.set', session_id: sessionId, state_key: stateKey, value, if_revision: revision }),
      keepalive: true,
    })
    return stateRead(data)
  } catch (error) {
    if (error instanceof DesktopApiError && error.status === 409 && error.data && typeof error.data === 'object') {
      throw new DesktopStateConflict(stateRead(error.data as StateRecord<T>))
    }
    throw error
  }
}
