export const CONTROL_PANEL_SERVICE_ID = 'control-panel'

export function buildAuthLoginTargetParams(redirectUrl: string) {
  if (redirectUrl) {
    return { redirect_url: redirectUrl }
  }
  return {
    target: {
      kind: 'system' as const,
      service_id: CONTROL_PANEL_SERVICE_ID,
    },
  }
}

/** `https://sys.<zone>` for the Zone root `zoneOrigin`: the Desktop's entry when the root is given to an App. */
export function sysDesktopOrigin(zoneOrigin: string): string {
  const root = new URL(zoneOrigin)
  return `${root.protocol}//sys.${root.host}`
}

/** Whether `address` is a page of the Desktop on `sys.<zone>`, for the Zone root `zoneOrigin`. */
export function isSysDesktopPage(address: string, zoneOrigin: string): boolean {
  if (!URL.canParse(address) || !URL.canParse(zoneOrigin)) return false
  return new URL(address).origin === sysDesktopOrigin(zoneOrigin)
}

export function resourceShareLoginId(address: string, origin: string): string | null {
  if (!URL.canParse(address)) return null
  const url = new URL(address)
  if (url.origin !== origin || url.username || url.password) return null
  return /^\/sso\/share\/(inv-[A-Za-z0-9_-]{32})$/.exec(url.pathname)?.[1] ?? null
}
