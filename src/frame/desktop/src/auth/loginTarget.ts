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
