import { useCallback, useEffect, useRef, useState } from 'react'
import { buckyos, getActiveSessionToken } from 'buckyos'
import { mockRefreshDesktopSession, requestAppLaunch } from '../../api/app_launch'
import type { AppNotRunningState } from '@buckyos/desktop-shared/controlPanel/appLaunch'
import { redirectToDesktopLogin } from '../../auth/loginRedirect'
import { isMockRuntime } from '../../runtime'

export type AppLaunchOutcome =
  | { kind: 'ready'; url: string }
  | { kind: 'not_running'; state: AppNotRunningState }
  /** `starting`: the App's service does not answer yet and the launch asks again; `timeout`: it gave up. */
  | { kind: 'starting' | 'timeout' | 'access_denied' | 'invalid_target' | 'session_inactive' | 'failed' | 'signed_out' }

/** How long a window waits for a starting App before it offers retry. */
export const APP_START_TIMEOUT_MS = 30_000
const startPollDelay = (poll: number) => Math.min(500 * 2 ** poll, 3_000)

let sessionRefresh: Promise<boolean> | undefined

/** One forced refresh of the desktop session shared by every window that needs it. */
function refreshDesktopSession(): Promise<boolean> {
  sessionRefresh ??= (async () => {
    if (isMockRuntime()) return mockRefreshDesktopSession()
    // The SDK only goes to /sso_refresh once it holds no usable token.
    buckyos.logout(false)
    return Boolean(await getActiveSessionToken().catch(() => null))
  })().finally(() => { sessionRefresh = undefined })
  return sessionRefresh
}

async function launchOnce(appInstanceId: string, appUrl: string): Promise<AppLaunchOutcome> {
  let result = await requestAppLaunch(appInstanceId, appUrl)
  if (result?.status === 'source_session_inactive') {
    if (!(await refreshDesktopSession())) {
      redirectToDesktopLogin()
      return { kind: 'signed_out' }
    }
    result = await requestAppLaunch(appInstanceId, appUrl)
  }
  switch (result?.status) {
    case 'ready': return { kind: 'ready', url: result.callback_url }
    case 'starting': return { kind: 'starting' }
    case 'not_running': return { kind: 'not_running', state: result.state }
    case 'access_denied': return { kind: 'access_denied' }
    case 'invalid_target': return { kind: 'invalid_target' }
    case 'source_session_inactive': return { kind: 'session_inactive' }
    default: return { kind: 'failed' }
  }
}

// A StrictMode re-run of the same launch joins the request already in flight instead of
// issuing a second session.
const inflight = new Map<string, Promise<AppLaunchOutcome>>()

function launchApp(key: string, appInstanceId: string, appUrl: string): Promise<AppLaunchOutcome> {
  let pending = inflight.get(key)
  if (!pending) {
    pending = launchOnce(appInstanceId, appUrl).finally(() => inflight.delete(key))
    inflight.set(key, pending)
  }
  return pending
}

/**
 * Signs the desktop user into the App before its iframe loads: resolves to the one-time
 * callback URL to navigate the iframe to. A new `appUrl` (re-navigation) prepares a new launch;
 * answers for an older one are dropped. While the App is starting the launch asks again, backing off, for up to
 * {@link APP_START_TIMEOUT_MS}; unmounting (the window closed) stops it.
 */
export function useAppLaunch(appInstanceId: string | undefined, appUrl: string | undefined, launchKey = '') {
  const [attempt, setAttempt] = useState(0)
  const [poll, setPoll] = useState<{ key: string; count: number }>()
  const [settled, setSettled] = useState<{ key: string; outcome: AppLaunchOutcome }>()
  const waitingSince = useRef<{ key: string; at: number }>(undefined)
  const key = appInstanceId && appUrl ? `${attempt}\n${launchKey}\n${appInstanceId}\n${appUrl}` : undefined
  const count = poll && poll.key === key ? poll.count : 0
  useEffect(() => {
    if (!key || !appInstanceId || !appUrl) return
    let live = true
    let timer: number | undefined
    void launchApp(`${key}\n${count}`, appInstanceId, appUrl).then((outcome) => {
      if (!live) return
      if (outcome.kind !== 'starting') return setSettled({ key, outcome })
      const now = Date.now()
      if (waitingSince.current?.key !== key) waitingSince.current = { key, at: now }
      const left = waitingSince.current.at + APP_START_TIMEOUT_MS - now
      if (left <= 0) return setSettled({ key, outcome: { kind: 'timeout' } })
      setSettled({ key, outcome })
      timer = window.setTimeout(() => setPoll({ key, count: count + 1 }), Math.min(startPollDelay(count), left))
    })
    return () => { live = false; window.clearTimeout(timer) }
  }, [key, count, appInstanceId, appUrl])
  const retry = useCallback(() => setAttempt((value) => value + 1), [])
  return { outcome: settled && settled.key === key ? settled.outcome : undefined, retry }
}
