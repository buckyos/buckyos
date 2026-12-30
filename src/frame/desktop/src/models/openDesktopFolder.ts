import { listDesktopFolder, type DesktopFolderListing } from '../api/desktop_items'
import { readDesktopState } from '../api/desktop_state'
import { APPEARANCE_STATE_KEY, readAppearance } from '../desktop/appearance/model'
import { translateNow, translatorFor } from '../i18n/translate'
import { desktopSeed } from './desktopFolder'

/**
 * Lists the account's Desktop folder, creating it with the default items for a new account. They are written in
 * the account's language, which for the Zone's owner is the one chosen at activation; from then on they are the
 * user's own and stay as they are when the language changes.
 */
export async function openDesktopFolder(): Promise<DesktopFolderListing> {
  const folder = await listDesktopFolder()
  if (!folder.missing) return folder
  const { locale } = readAppearance((await readDesktopState(APPEARANCE_STATE_KEY)).value)
  return listDesktopFolder(desktopSeed(locale ? await translatorFor(locale) : translateNow))
}
