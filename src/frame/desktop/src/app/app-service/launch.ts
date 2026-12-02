import { z } from 'zod'

/** Launch parameters of App Service: one service's details, the install wizard, or the packages the user published. */
export const appServiceLaunchSchema = z.union([
  z.object({ page: z.literal('detail'), serviceId: z.string().min(1) }),
  z.object({ page: z.literal('install') }),
  z.object({ page: z.literal('shelf') }),
])
