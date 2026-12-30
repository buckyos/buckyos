/* eslint-disable react-refresh/only-export-components */
import {
  Archive, Check, Copy, Download, Edit3, ExternalLink, FilePlus, Filter, FolderDown, FolderPlus, Fullscreen, Image, Import,
  Info, Link, ListChecks, LogOut, Minimize2, Pin, Plus, RefreshCw, RotateCw, Search, Send, Settings, Share2, Star, Trash2,
  Upload, X, type LucideIcon,
} from 'lucide-react'
import { menuImage } from '@buckyos/desktop-shared/appframe/header'

/** Icon names an App may give a menu item (`HeaderMenuItem.icon`); another name shows no icon. */
const icons: Record<string, LucideIcon> = {
  add: Plus, plus: Plus, new: Plus, 'file-plus': FilePlus, 'folder-plus': FolderPlus, refresh: RefreshCw, reload: RefreshCw,
  edit: Edit3, delete: Trash2, trash: Trash2, copy: Copy, share: Share2, send: Send, link: Link, download: Download,
  upload: Upload, open: ExternalLink, 'external-link': ExternalLink, settings: Settings, info: Info, search: Search,
  filter: Filter, select: ListChecks, star: Star, pin: Pin, archive: Archive, check: Check, close: X, logout: LogOut,
  save: FolderDown, import: Import, image: Image, rotate: RotateCw, fit: Minimize2, fullscreen: Fullscreen,
}

/** Whether `HeaderMenuIcon` draws something for this icon. */
export const hasHeaderIcon = (icon: string | undefined) => Boolean(menuImage(icon) || (icon && icon in icons))

export function HeaderMenuIcon({ icon, size = 16 }: { icon?: string; size?: number }) {
  const image = menuImage(icon)
  if (image) return <img src={image} alt="" width={size} height={size} className="shrink-0" />
  const Icon = icon ? icons[icon] : undefined
  return Icon ? <Icon size={size} aria-hidden className="shrink-0" /> : null
}
