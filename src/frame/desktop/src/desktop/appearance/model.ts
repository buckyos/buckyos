/* The account's appearance (`@buckyos/desktop-shared/appearance/model`) with the languages of this UI. */

import { supportedLocales, type SupportedLocale } from '../../models/ui'
import { readAppearance as readAccountAppearance, type AccountAppearance as SharedAppearance } from '@buckyos/desktop-shared/appearance/model'

export {
  APPEARANCE_STATE_KEY,
  appearanceFields,
  planSync,
  sameValue,
  type AppearanceField,
} from '@buckyos/desktop-shared/appearance/model'

export type AccountAppearance = SharedAppearance<SupportedLocale>

export const readAppearance = (raw: unknown): Partial<AccountAppearance> => readAccountAppearance(raw, supportedLocales)
