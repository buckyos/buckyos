import type { SupportedLocale } from '../models/ui'
import { dictionaries, localeDictionary } from './dictionaries'
import { currentTextLocale } from './language'

/** Text outside React follows the dictionary this document is displaying. */
export function translateNow(key: string, fallback?: string): string {
  return dictionaries[currentTextLocale()][key] ?? dictionaries.en[key] ?? fallback ?? key
}

/** Text in a language that need not be the one on screen. */
export async function translatorFor(locale: SupportedLocale): Promise<typeof translateNow> {
  const table = await localeDictionary(locale)
  return (key, fallback) => table[key] ?? dictionaries.en[key] ?? fallback ?? key
}
