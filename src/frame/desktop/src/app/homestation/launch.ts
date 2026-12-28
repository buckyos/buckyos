import { createContext } from 'react'
import { z } from 'zod'
import { desktopUIStore } from '../../models/DesktopUIDataModel'

export const HOMESTATION_APP_ID = 'homestation'

/** A source whose items HomeStation lists (`sources.items`): a Spider source id, or one of HomeStation's own sources. */
export const homeStationSourceSchema = z.object({
  kind: z.enum(['spider', 'homestation']),
  id: z.string().min(1).max(256),
  /** Its name, shown until HomeStation answers with its own. */
  title: z.string().min(1).max(500).optional(),
})

export type HomeStationSource = z.infer<typeof homeStationSourceSchema>

/** Launch parameters of HomeStation: a new post, empty, with what the system share dialog handed over (`shareId`: its
 * content is asked for with this id) or pre-filled by AI Workspace's “发布到 HomeStation” (`compose`); everything one source
 * brought in (`source`, the Agent browser's source list); the AI Thread wizard (`newThread`, with `follow` its
 * “Follow up” part open: the Agent browser's “add a pictorial”). */
export const homeStationLaunchSchema = z.union([
  z.object({ entry: z.string().min(1), comment: z.string().min(1) }),
  z.object({ draft: z.string().min(1) }),
  z.object({ newPost: z.literal(true) }), z.object({ shareId: z.string().min(1).max(64) }), z.object({
  compose: z.object({
    link: z.object({ url: z.string().url(), title: z.string().min(1).max(120), summary: z.string().max(280).optional(), cover: z.string().min(1).optional() }).optional(),
    text: z.string().max(2000).optional(),
    /** Files as Apps passed them before `shareContent` (0.7.0). They are not taken any more; the composer says so. */
    attachments: z.array(z.unknown()).optional().catch(undefined),
    /** `work`: the link is an AI workspace or canvas shared from AI Workspace (P3, P8). */
    category: z.literal('work').optional(),
    /** The workspace (and canvas) the link names: HomeStation makes the card's summary and cover from it before the
     * composer opens, unless `link.cover` is already there. */
    work: z.object({ workspaceId: z.string().min(1), surfaceId: z.string().min(1).optional() }).optional(),
  }),
}), z.object({ source: homeStationSourceSchema }), z.object({ newThread: z.object({ follow: z.boolean().optional() }) })])

export type HomeStationLaunch = z.infer<typeof homeStationLaunchSchema>
export type HomeStationCompose = Extract<HomeStationLaunch, { compose: unknown }>['compose']

/** The launch's post still waits for its work card (summary, cover) from AI Workspace. */
export function awaitsWorkCard(launch: HomeStationLaunch | undefined): launch is Extract<HomeStationLaunch, { compose: unknown }> {
  return Boolean(launch && 'compose' in launch && launch.compose.work && !launch.compose.link?.cover)
}

/** The pending pre-filled post: full composers start from it until a post is published. */
export const ComposePrefillContext = createContext<{ peek: () => HomeStationCompose | null; clear: () => void }>({ peek: () => null, clear: () => {} })

function openHomeStation(payload: HomeStationLaunch) {
  desktopUIStore.openAppWindow(HOMESTATION_APP_ID, { launch: { requestId: crypto.randomUUID(), payload } })
}

/** Everything one source brought into HomeStation (its Inbox and every reading list), newest first. */
export function openHomeStationSource(source: HomeStationSource): void {
  openHomeStation({ source })
}

/** The AI Thread wizard with “Follow up” open: a Thread the Agent turns into a pictorial. */
export function openHomeStationNewThread(): void {
  openHomeStation({ newThread: { follow: true } })
}
