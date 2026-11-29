import { FolderOpen } from 'lucide-react'
import { useCallback, useEffect, useEffectEvent, useMemo, useState } from 'react'
import { useMobileBackHandler } from '../../../desktop/windows/MobileNavContext'
import { useI18n } from '../../../i18n/provider'
import { ContentPreview, type ContentPreviewProps } from '../../ContentPreview'
import { PreviewFolderPage } from '../../preview/PreviewFolderPage'
import type { PreviewSessionContext } from '../../preview/types'
import { useFolderList, type FileItem } from '../backend'
import { DownloadButton, SaveButton } from './AttachmentFileActions'
import { folderInnerPath, folderMemberSource, folderRootUrl, isMessageFolderSource, registerMessageFolderReader } from './folderSource'

registerMessageFolderReader()

interface FolderPage {
  label: string
  url: string
  selected?: string
  scroll?: number
}

export function MessageFolderPreview(props: ContentPreviewProps) {
  const { source, onRequestExit: exit } = props
  if (!isMessageFolderSource(source)) throw new Error('Invalid folder attachment')
  const { t } = useI18n()
  const [pages, setPages] = useState<FolderPage[]>(() => [{ label: source.value.name, url: folderRootUrl(source) }])
  const [file, setFile] = useState<FileItem | null>(null)
  const page = pages[pages.length - 1]
  const list = useFolderList(page.url, 'name', 'asc')
  const selected = page.selected ? list.loadedItemByKey(page.selected)?.entry : undefined
  const actionUrl = selected?.path ?? page.url
  const actionName = selected?.name ?? page.label
  const innerPath = folderInnerPath(actionUrl) || undefined
  const isFile = !!selected && selected.kind !== 'folder'

  const remember = useCallback((patch: Partial<Pick<FolderPage, 'selected' | 'scroll'>>) => {
    setPages(all => [...all.slice(0, -1), { ...all[all.length - 1], ...patch }])
  }, [])
  const openFolder = (url: string) => {
    const ancestor = pages.findIndex(folder => folder.url === url)
    if (ancestor >= 0) {
      setPages(pages.slice(0, ancestor + 1))
      return
    }
    const entry = list.loadedItemByKey(url)?.entry
    if (entry) setPages([...pages.slice(0, -1), { ...page, selected: url }, { label: entry.name, url }])
  }
  const back = useCallback(() => {
    if (file) setFile(null)
    else if (pages.length > 1) setPages(all => all.slice(0, -1))
    else exit?.()
  }, [file, pages.length, exit])
  const canBack = !!file || pages.length > 1 || !!exit
  useMobileBackHandler(canBack ? back : null)

  const reportFolder = useEffectEvent(() => {
    props.onItemChanged?.({ id: page.url, source, title: page.label, index: 0, count: 1 })
  })
  useEffect(() => { if (!file) reportFolder() }, [page.url, file])

  const session = useMemo<PreviewSessionContext | undefined>(() => file ? {
    kind: 'provider',
    sessionId: page.url,
    currentItemId: file.key,
    navigation: 'bounded',
    provider: {
      listItems: async (signal = new AbortController().signal) => (await list.enumerate(signal))
        .filter(item => item.entry.kind !== 'folder')
        .map(({ key, entry }) => ({ id: key, title: entry.name, source: folderMemberSource(source, entry.path, entry.objId) })),
    },
  } : undefined, [source, file, page.url, list])

  if (file) {
    return (
      <ContentPreview
        {...props}
        source={folderMemberSource(source, file.entry.path, file.entry.objId)}
        session={session}
        onRequestExit={back}
        titleInHost={false}
        onItemChanged={item => {
          remember({ selected: item.id })
          props.onItemChanged?.(item)
        }}
      />
    )
  }

  return (
    <div className="files-ui flex h-full w-full flex-col bg-[color:var(--cp-surface-opaque)]" data-testid="attachment-folder-preview">
      <PreviewFolderPage
        list={list}
        currentUrl={page.url}
        crumbs={pages}
        icon={<FolderOpen size={16} className="ml-1 shrink-0 text-[color:var(--cp-accent)]" />}
        selectedKey={page.selected}
        onSelectKey={selected => remember({ selected })}
        scroll={page.scroll}
        onScroll={scroll => remember({ scroll })}
        onOpenFolder={openFolder}
        onOpenFile={item => { remember({ selected: item.key }); setFile(item) }}
        onBack={canBack ? back : undefined}
        onClose={props.titleInHost ? undefined : exit}
        autoFocus={props.autoFocus}
        actions={
          <span key={actionUrl} className="flex items-center">
            <SaveButton attachment={source.value} name={actionName} kind={isFile ? 'file' : 'dir'} innerPath={innerPath} compact />
            {isFile ? <DownloadButton attachment={source.value} name={actionName} innerPath={innerPath} compact /> : null}
          </span>
        }
        emptyState={{ title: t('archive.emptyFolder.title', 'This folder is empty'), icon: <FolderOpen size={32} strokeWidth={1.5} /> }}
      />
    </div>
  )
}
