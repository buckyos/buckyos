/* A garden App leaving (M7): uninstalling it does not touch the Spider library, so its grant in `spider.json` would let
 * a later App with the same AppInstanceId read without being granted again. Whoever uninstalls a garden App (App
 * Service) warns with `gardenGrant` first and calls `revokeGardenGrants` once the uninstall went through. Only the
 * owner's own library is written: a garden of another user keeps its grant, which HomeStation ignores while the App is
 * not installed. */

import { readSpider, revokeGarden, type GardenGrant } from './data'
import { getReadingServices, isGardenApp } from './services'

export { isGardenApp }

const ownerOf = (appInstanceId: string): string => appInstanceId.slice(appInstanceId.lastIndexOf('@') + 1)

async function ownLibrary(appInstanceId: string) {
  const library = await (await getReadingServices()).library()
  return ownerOf(appInstanceId) === library.userId ? library : null
}

/** What the garden App may read now; null when it has no grant or it is not the signed-in user's garden. */
export async function gardenGrant(appInstanceId: string): Promise<GardenGrant | null> {
  const library = await ownLibrary(appInstanceId)
  if (!library) return null
  return (await readSpider(library))?.spider.gardens[appInstanceId] ?? null
}

/** Removes the grant of the garden App `<app_id>@<user>` from the signed-in user's library; false when there was none to remove. */
export async function revokeGardenGrants(appInstanceId: string): Promise<boolean> {
  const library = await ownLibrary(appInstanceId)
  return library ? revokeGarden(library, appInstanceId) : false
}
