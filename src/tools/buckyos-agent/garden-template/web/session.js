// The visitor's session on this App's host, the way the browser SDK gets it (`buckyos.getAccountInfo()`,
// `getCurrentIdentity()`; design/sdk/SSO.md): `POST /sso_refresh` on the page's own host answers with the session token
// and whom it speaks for, or 401 when there is no session. The SDK itself is an npm package for a bundler, and the
// page has no build step. The token goes to the read API as `Authorization: Bearer`; without one the garden is read
// anonymously.

// The session lasts 15 minutes; it is renewed every 10 while the page is visible.
const KEEP_MS = 600000

let current = null
let flight = null
let renewedAt = 0
let timer = 0

export function renew() {
  flight ??= fetch('/sso_refresh', { method: 'POST', credentials: 'include', cache: 'no-store' })
    .then(async (response) => {
      const body = response.ok ? await response.json() : await response.arrayBuffer().then(() => null)
      const identity = body?.identity
      const known = identity?.kind === 'account' || identity?.kind === 'external'
      current = typeof body?.session_token === 'string' && body.session_token && known ? { token: body.session_token, identity } : null
    })
    // no answer: what there was still holds
    .catch(() => {})
    .finally(() => {
      flight = null
      renewedAt = Date.now()
      keep()
    })
  return flight
}

export const token = () => current?.token ?? null

/** The session is the garden owner's: only the owner's reading is reported. */
export const isOwner = (user) => current?.identity?.kind === 'account' && current.identity.user_id === user

function keep() {
  clearTimeout(timer)
  if (!current || document.visibilityState !== 'visible') return
  const wait = renewedAt + KEEP_MS - Date.now()
  if (wait > 0) timer = setTimeout(keep, wait)
  else renew()
}

document.addEventListener('visibilitychange', keep)
