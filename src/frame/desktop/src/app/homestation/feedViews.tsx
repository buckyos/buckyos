/* ── The views of the reading feed: what kind of item it shows and how it reads ── */

import { FileText, Image, LayoutList, MonitorPlay } from 'lucide-react'
import type { FeedFilter } from './datamodel/types'
import type { ReadingMode } from './types'

/** What kind of item the feed shows: one at a time (on a phone, the tabs of the title row's second row). */
export const filterOptions: { id: FeedFilter; labelKey: string; fallback: string }[] = [
  { id: 'all', labelKey: 'homestation.filter.all', fallback: 'All' },
  { id: 'following', labelKey: 'homestation.filter.following', fallback: 'Following' },
  { id: 'news', labelKey: 'homestation.filter.news', fallback: 'News' },
  { id: 'images', labelKey: 'homestation.filter.images', fallback: 'Images' },
  { id: 'videos', labelKey: 'homestation.filter.videos', fallback: 'Videos' },
  { id: 'longform', labelKey: 'homestation.filter.longform', fallback: 'Long-form' },
]

/** How the feed reads (on a phone, the title row's menu). */
export const readingModeOptions: { id: ReadingMode; labelKey: string; fallback: string; icon: (size: number) => React.ReactNode }[] = [
  { id: 'standard', labelKey: 'homestation.mode.standard', fallback: 'Standard', icon: size => <LayoutList size={size} /> },
  { id: 'image', labelKey: 'homestation.mode.image', fallback: 'Images first', icon: size => <Image size={size} /> },
  { id: 'longform', labelKey: 'homestation.mode.longform', fallback: 'Long-form', icon: size => <FileText size={size} /> },
  { id: 'immersive', labelKey: 'homestation.mode.immersive', fallback: 'Immersive', icon: size => <MonitorPlay size={size} /> },
]
