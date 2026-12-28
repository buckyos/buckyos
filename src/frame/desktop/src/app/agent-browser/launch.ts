import { z } from 'zod'
import { desktopUIStore } from '../../models/DesktopUIDataModel'

export const AGENT_BROWSER_APP_ID = 'agent-browser'

/** What the stage shows: the App's home, or the browser's page. */
export const browserViews = ['home', 'page'] as const
export type BrowserView = (typeof browserViews)[number]

/** The parameters of a launch, in the order a link spells them after the Agent. */
export const agentBrowserLaunchParams = ['mode', 'url', 'chat', 'upgrade', 'source', 'garden', 'thread'] as const

/** `1` / `true` in a link, a boolean in a launch. */
const flag = z.preprocess((value) => (value === '1' || value === 'true' ? true : value === '0' || value === 'false' ? false : value), z.boolean())

/**
 * Launch parameters of the Agent browser: whose browser (the Agent's AgentId or DID) and where it opens. Without an
 * Agent it opens the last one used, or asks when the user has several. Without `mode` it opens on the last page of
 * the browser, or at home when the browser has no tab or cannot be used. `url` is opened in the browser. `chat` opens
 * the conversation with it. `upgrade` (an upgrade request of the sources' maintenance Goal), `source` (a Spider
 * source id), `garden` (a garden's App name) and `thread` (a HomeStation thread id) are handled by home, which shows first.
 */
export const agentBrowserLaunchSchema = z.object({
  agent: z.string().min(1).optional(),
  mode: z.enum(browserViews).optional(),
  url: z.string().min(1).max(4096).optional(),
  chat: flag.optional(),
  upgrade: z.string().min(1).max(64).optional(),
  source: z.string().min(1).max(128).optional(),
  garden: z.string().min(1).max(128).optional(),
  thread: z.string().min(1).max(128).optional(),
})

export type AgentBrowserLaunch = z.infer<typeof agentBrowserLaunchSchema>

/** What home takes from a launch, once. */
export type HomeLaunch = Pick<AgentBrowserLaunch, 'upgrade' | 'source' | 'garden' | 'thread'>

/** A launch as the parameters of a link: `chat` is `1`. */
export function agentBrowserLaunchQuery(launch: AgentBrowserLaunch): Record<string, string | undefined> {
  return { ...launch, chat: launch.chat ? '1' : undefined }
}

export function openAgentBrowser(launch: AgentBrowserLaunch = {}) {
  return desktopUIStore.openAppWindow(AGENT_BROWSER_APP_ID, {
    launch: { requestId: crypto.randomUUID(), payload: launch },
  })
}

/**
 * Opens the App for a Desktop link to it (`/?agent_browser=…`, as a notification carries one) from where the link is
 * pressed, without loading the Desktop for it: a window of the Desktop, or the App's own page when the link is on
 * another App's page (a browser tab, the BuckyOS client). False when the link is not one of the App's.
 */
export function openAgentBrowserLink(link: string): boolean {
  let url: URL
  try {
    url = new URL(link, window.location.origin)
  } catch {
    return false
  }
  const launch = url.origin === window.location.origin && url.pathname === '/' ? agentBrowserLaunchFromParams(url.searchParams) : null
  if (!launch) return false
  openAgentBrowser(launch)
  return true
}

/** The launch of the Desktop link `?agent_browser=<agent>[&mode=home|page][&url=…][&chat=1][&upgrade=…][&source=…][&garden=…][&thread=…]`, or null without one. */
export function agentBrowserLaunchFromParams(params: URLSearchParams): AgentBrowserLaunch | null {
  if (!params.has('agent_browser')) return null
  const parsed = agentBrowserLaunchSchema.safeParse({
    ...(params.get('agent_browser') ? { agent: params.get('agent_browser') } : {}),
    ...Object.fromEntries(agentBrowserLaunchParams.flatMap((name) => (params.get(name) ? [[name, params.get(name)]] : []))),
  })
  return parsed.success ? parsed.data : {}
}
