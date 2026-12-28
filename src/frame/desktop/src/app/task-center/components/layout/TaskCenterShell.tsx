/* ── TaskCenter shell: pages beside a detail panel on a desktop, pages then detail on a phone ── */

import { useCallback, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react'
import { useI18n } from '../../../../i18n/provider'
import { useFormFactor } from '../../../../models/DesktopUIDataModel'
import { Sidebar } from './Sidebar'
import { useMobileBackHandler, useMobileHeader } from '../../../../desktop/windows/MobileNavContext'
import { useAppPath } from '../../../pathContext'
import { appPath } from '../../../standalone/address'
import { NAV_ITEMS, NAV_LABELS, type TaskCenterPage, type TaskCenterNav } from './navigation'
import { useTaskCenterStore } from '../../hooks/use-task-center-store'
import { HomePage } from '../../pages/HomePage'
import { TasksPage } from '../../pages/TasksPage'
import { ScheduledTasksPage } from '../../pages/ScheduledTasksPage'
import { SystemEventsPage } from '../../pages/SystemEventsPage'
import { TaskDetailPage } from '../../pages/TaskDetailPage'
import '../../taskCenter.css'

/** Below this width the detail panel covers the list instead of narrowing it. */
const OVERLAY_BELOW = 900

interface TaskCenterShellProps {
  /**
   * Initial navigation target. Only read on mount: the standalone route
   * remounts the shell (via `key`) whenever the `?taskid` query changes, so
   * no effect is needed to resync it.
   */
  initialTaskId?: string | null
}

export function TaskCenterShell({ initialTaskId }: TaskCenterShellProps) {
  const { t } = useI18n()
  const store = useTaskCenterStore()
  const [nav, setNav] = useState<TaskCenterNav>(
    initialTaskId ? { page: 'tasks', taskId: initialTaskId } : { page: 'home' },
  )
  const isMobile = useFormFactor() === 'mobile'
  const rootRef = useRef<HTMLDivElement | null>(null)
  const mainRef = useRef<HTMLElement | null>(null)
  const listScroll = useRef(0)
  const [width, setWidth] = useState(0)

  useLayoutEffect(() => {
    const root = rootRef.current
    if (!root) return
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width))
    observer.observe(root)
    return () => observer.disconnect()
  }, [isMobile])

  // A phone shows the detail in place of the list: the detail starts at its
  // top and going back returns to where the list was.
  const mobileTaskId = isMobile ? nav.taskId : undefined
  useLayoutEffect(() => {
    mainRef.current?.scrollTo({ top: mobileTaskId ? 0 : listScroll.current })
  }, [nav.page, mobileTaskId])

  const navigate = (next: TaskCenterNav) => {
    if (next.page !== nav.page) listScroll.current = 0
    else if (!nav.taskId && next.taskId) listScroll.current = mainRef.current?.scrollTop ?? 0
    setNav(next)
  }
  const handlePage = (page: TaskCenterPage) => navigate({ page })
  const close = useCallback(() => setNav((current) => ({ page: current.page })), [])

  useMobileBackHandler(isMobile && nav.taskId ? close : null)
  // A phone's pages are the title row's tabs; an open task is a page of its own, titled by the task.
  useMobileHeader(isMobile ? (nav.taskId ? { title: store.getTaskById(nav.taskId)?.title, second_row: null } : {
    second_row: {
      kind: 'tabs',
      items: NAV_ITEMS.map((item) => ({ id: item.key, label: t(NAV_LABELS[item.key].key, NAV_LABELS[item.key].fallback), active: nav.page === item.key })),
    },
  }) : null, (event) => {
    const page = NAV_ITEMS.find((item) => item.key === event.id)?.key
    if (event.kind === 'item' && page) handlePage(page)
  })
  useAppPath(appPath('', { taskid: nav.taskId }))

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    // Dialogs render in portals; their Escape is theirs.
    if (event.key !== 'Escape' || !nav.taskId || !rootRef.current?.contains(event.target as Node)) return
    close()
  }

  const selectedId = isMobile ? undefined : nav.taskId
  const pageProps = { onNavigate: navigate, selectedId }
  const page = (() => {
    switch (nav.page) {
      case 'tasks':
        return <TasksPage {...pageProps} followFocus={!isMobile && nav.taskId != null} />
      case 'schedules':
        return <ScheduledTasksPage {...pageProps} />
      case 'events':
        return <SystemEventsPage {...pageProps} />
      default:
        return <HomePage {...pageProps} />
    }
  })()
  const pageBody = (
    <>
      {store.listState === 'loading' && (
        <p className="tc-muted py-4" role="status">{t('taskCenter.tasks.loading', 'Loading tasks…')}</p>
      )}
      {store.listState === 'error' && (
        <div className="flex items-center gap-3 py-3" role="alert">
          <span>{t('taskCenter.tasks.loadFailed', 'Could not load tasks.')}</span>
          <button className="tc-btn" type="button" onClick={() => void store.refresh()}>
            {t('taskCenter.tasks.retry', 'Retry')}
          </button>
        </div>
      )}
      {(store.listState === 'ready' || store.getAllTasks().length > 0) && page}
    </>
  )
  const detail = (variant: 'panel' | 'page') =>
    nav.taskId ? (
      <TaskDetailPage
        key={nav.taskId}
        taskId={nav.taskId}
        page={nav.page}
        variant={variant}
        onNavigate={navigate}
        onClose={close}
      />
    ) : null

  if (isMobile) {
    return (
      <div ref={rootRef} className="tc flex h-full w-full flex-col">
        <main ref={mainRef} className="min-h-0 flex-1 overflow-y-auto">
          <div className="p-4">
            <div hidden={nav.taskId != null}>{pageBody}</div>
            {detail('page')}
          </div>
        </main>
      </div>
    )
  }

  return (
    <div ref={rootRef} className="tc flex h-full w-full" onKeyDown={handleKeyDown}>
      <Sidebar currentPage={nav.page} onNavigate={handlePage} />
      <div className="relative flex min-w-0 flex-1">
        <main ref={mainRef} className="desktop-scrollbar min-w-0 flex-1 overflow-y-auto">
          <div className="px-6 py-5">{pageBody}</div>
        </main>
        {nav.taskId && (
          <aside
            className="tc-panel"
            data-overlay={width > 0 && width < OVERLAY_BELOW ? '' : undefined}
            aria-label={t('taskCenter.detail.info', 'Details')}
            data-testid="task-detail-panel"
          >
            {detail('panel')}
          </aside>
        )}
      </div>
    </div>
  )
}
