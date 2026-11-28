import { z } from 'zod'
import type { AICenterPage } from './components/layout/nav'

const pages = ['home', 'providers', 'providers/add', 'models', 'usecases', 'routing-groups', 'routing', 'playground', 'usage', 'policies', 'prices', 'credit', 'api-tokens'] as const satisfies readonly AICenterPage[]

/** Launch parameters of AI Center: the page it opens on. */
export const aiCenterLaunchSchema = z.object({ page: z.enum(pages) })
