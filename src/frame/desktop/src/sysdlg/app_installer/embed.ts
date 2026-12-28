import { z } from 'zod'
import { PIKG_LANDING_KINDS, type PikgLandingKind } from './wire'
import type { AppInstallerDialogResult, PikgInstallerLaunch } from './launch'

/**
 * What a Web App may ask the installer dialog for (`sysdlg.open('sysdlg/app_installer', …)` and the standalone
 * `buckyos.sysdlg-embed` page): a Zone file, or the picker; the kind it expects; the Agent it means. Everything else
 * (who installs, what is approved) is the dialog's. The App is untrusted: these bounds are the whole contract.
 */
const embedParamsSchema = z.object({
  zone_path: z.string().min(2).max(4096).regex(/^\//).refine(path => !path.split('/').includes('..') && !/[\\\0]/.test(path)).optional(),
  expect_kind: z.enum(PIKG_LANDING_KINDS as [PikgLandingKind, ...PikgLandingKind[]]).optional(),
  agent_id: z.string().min(1).max(256).regex(/^[\w.@:-]+$/).optional(),
}).strict()

export type AppInstallerEmbedParams = z.infer<typeof embedParamsSchema>

export function readAppInstallerEmbedParams(value: unknown): PikgInstallerLaunch | null {
  const parsed = embedParamsSchema.safeParse(value ?? {})
  if (!parsed.success) return null
  const { zone_path, expect_kind, agent_id } = parsed.data
  const options = { ...(expect_kind ? { expectKind: expect_kind } : {}), ...(agent_id ? { agentId: agent_id } : {}) }
  return zone_path ? { zonePath: zone_path, source: { kind: 'zone_file' }, ...options } : { pick: true, ...options }
}

/** What crosses back to the App: whether something was installed, and what. */
export type AppInstallerEmbedResult =
  | { action: 'installed'; kind: PikgLandingKind; app_id: string; version: string; detail?: string }
  | { action: 'closed' }

export function appInstallerEmbedResult(result: AppInstallerDialogResult | undefined): AppInstallerEmbedResult {
  return result?.action === 'installed'
    ? { action: 'installed', kind: result.kind, app_id: result.app_id, version: result.version, ...(result.detail ? { detail: result.detail } : {}) }
    : { action: 'closed' }
}
