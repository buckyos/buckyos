import { useMediaQuery } from '@mui/material'
import { ArrowLeft, ChevronRight, X } from 'lucide-react'
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { MainContent } from '../../app/filebrowser/MainContent'
import type { FileItemList } from '../../app/filebrowser/data/FileItemList'
import type { FileItem } from '../../app/filebrowser/data/FolderReader'
import type { UrlCrumb } from '../../app/filebrowser/data/urls'
import type { ViewMode } from '../../app/filebrowser/types'
import { useI18n } from '../../i18n/provider'

function readViewMode(): ViewMode {
  try {
    return localStorage.getItem('files.view') === 'icon' ? 'icon' : 'list'
  } catch {
    return 'list'
  }
}

interface PreviewFolderPageProps {
  currentUrl: string
  list: FileItemList
  crumbs: UrlCrumb[]
  icon: ReactNode
  selectedKey?: string
  onSelectKey: (key: string | undefined) => void
  scroll?: number
  onScroll?: (scroll: number) => void
  onOpenFolder: (url: string) => void
  onOpenFile: (item: FileItem) => void
  onBack?: () => void
  onClose?: () => void
  backTestId?: string
  autoFocus?: boolean
  actions?: ReactNode
  banner?: ReactNode
  /** A source-specific error state may replace the list. */
  children?: ReactNode
  readOnlyNote?: string
  emptyState: { title: string; body?: string; icon?: ReactNode }
}

/** Files' list, navigation and selection conventions for folders opened in Preview. */
export function PreviewFolderPage({
  currentUrl, list, crumbs, icon, selectedKey, onSelectKey, scroll, onScroll, onOpenFolder, onOpenFile,
  onBack, onClose, backTestId, autoFocus, actions, banner, children, readOnlyNote, emptyState,
}: PreviewFolderPageProps) {
  const { t } = useI18n()
  const isMobile = useMediaQuery('(max-width: 900px)')
  const [viewMode] = useState(readViewMode)
  const root = useRef<HTMLDivElement>(null)
  const selected = useMemo(() => new Set(selectedKey === undefined ? [] : [selectedKey]), [selectedKey])
  useEffect(() => {
    if (autoFocus) root.current?.focus({ preventScroll: true })
  }, [autoFocus, currentUrl])

  const open = (item: FileItem) => {
    if (item.entry.kind === 'folder') onOpenFolder(item.entry.path)
    else onOpenFile(item)
  }

  return (
    <div
      ref={root}
      tabIndex={-1}
      className="flex h-full w-full flex-col outline-none"
      onKeyDown={(event) => {
        if (event.defaultPrevented) return
        const target = event.target
        if (!(target instanceof HTMLElement) || !event.currentTarget.contains(target)) return
        if (target.closest('dialog,[role="dialog"]') !== event.currentTarget.closest('dialog,[role="dialog"]')) return
        if (event.key === 'Enter' && !isMobile && target.dataset.itemKey) {
          const item = list.loadedItemByKey(target.dataset.itemKey)
          if (item) {
            event.preventDefault()
            event.stopPropagation()
            open(item)
          }
          return
        }
        if (event.key !== 'Escape' || !onBack) return
        event.preventDefault()
        event.stopPropagation()
        onBack()
      }}
    >
      <header className="flex h-12 shrink-0 items-center gap-1 border-b border-[color:var(--files-hairline)] px-2">
        {onBack ? (
          <button type="button" aria-label={t('archive.back', 'Back')} title={t('archive.back', 'Back')} onClick={onBack} className="files-icon-btn" data-testid={backTestId}>
            <ArrowLeft size={16} />
          </button>
        ) : null}
        {icon}
        <nav className="flex min-w-0 flex-1 items-center gap-0.5 overflow-hidden pl-1 text-[13px]" aria-label={crumbs[0]?.label}>
          {crumbs.map((crumb, i) => (
            <span key={crumb.url} className="flex min-w-0 items-center gap-0.5">
              {i > 0 ? <ChevronRight size={14} className="shrink-0 text-[color:var(--cp-muted)]" /> : null}
              {i === crumbs.length - 1 ? (
                <span aria-current="page" className="truncate px-1 font-medium text-[color:var(--cp-text)]">{crumb.label}</span>
              ) : (
                <button type="button" className="h-6 truncate rounded-[6px] px-1 text-[color:var(--cp-muted)] transition-colors hover:bg-[color:var(--files-hover)] hover:text-[color:var(--cp-text)]" onClick={() => onOpenFolder(crumb.url)}>
                  {crumb.label}
                </button>
              )}
            </span>
          ))}
        </nav>
        {actions}
        {onClose ? (
          <button type="button" aria-label={t('common.close', 'Close')} onClick={onClose} className="files-icon-btn">
            <X size={16} />
          </button>
        ) : null}
      </header>
      {banner}
      <div className="min-h-0 flex-1">
        {children ?? (
          <MainContent
            list={list}
            viewMode={viewMode}
            selectedKeys={selected}
            onSelect={(item, modifiers) => {
              if (isMobile && !modifiers?.shift && !modifiers?.toggle) {
                open(item)
              } else {
                onSelectKey(item.key)
              }
            }}
            onOpenFolder={onOpenFolder}
            onOpenFile={onOpenFile}
            onClearSelection={() => onSelectKey(undefined)}
            currentUrl={currentUrl}
            isMobile={isMobile}
            scroll={scroll}
            onScroll={onScroll}
            thumbnailSource={() => null}
            readOnlyNote={readOnlyNote}
            emptyState={emptyState}
          />
        )}
      </div>
    </div>
  )
}
