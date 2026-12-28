import { createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { I18nProvider } from '../../../src/i18n/provider'
import { TaskCenterStoreContext, useTaskCenterStore } from '../../../src/app/task-center/hooks/use-task-center-store'
import { TaskDetailPage } from '../../../src/app/task-center/pages/TaskDetailPage'
import { TaskRow } from '../../../src/app/task-center/components/TaskTree'
import { useTaskText } from '../../../src/app/task-center/components/taskModel'
import { pollDownloadProgress } from './task-center-rpc'
import '../../../src/app/task-center/taskCenter.css'

function DownloadView() {
  const store = useTaskCenterStore()
  const text = useTaskText()
  const task = store.getTaskById('download')
  return createElement('div', { className: 'tc', style: { width: '600px' } },
    task && createElement(TaskRow, { task, text, onSelect: () => {} }),
    createElement(TaskDetailPage, { taskId: 'download', page: 'tasks', variant: 'page', onNavigate: () => {}, onClose: () => {} }))
}

export async function measureDownloadLayout() {
  document.getElementById('root')?.setAttribute('hidden', '')
  const host = document.createElement('div')
  document.body.append(host)
  const root = createRoot(host)
  const frames: Array<Record<string, unknown>> = []
  try {
    await pollDownloadProgress(async (stage, model) => {
      if (!frames.length) {
        root.render(createElement(I18nProvider, { locale: 'en' },
          createElement(TaskCenterStoreContext.Provider, { value: model }, createElement(DownloadView))))
      }
      await new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve())))
      const run = host.querySelector('[data-testid="task-run"]')
      const row = host.querySelector('.tc-row')
      const button = host.querySelector<HTMLButtonElement>('[data-testid="task-cancel"]')
      const download = host.querySelector('[data-testid="task-download-info"]')
      frames.push({
        stage, runTop: run?.getBoundingClientRect().top, runHeight: run?.getBoundingClientRect().height,
        rowHeight: row?.getBoundingClientRect().height,
        rowProgress: row?.querySelector('.tc-row-progress .tc-num')?.textContent,
        progress: run?.querySelector('[role="progressbar"]')?.getAttribute('aria-valuenow') ?? null,
        cancelVisible: !!button && button.getBoundingClientRect().height > 0,
        cancelDisabled: button?.disabled,
        downloadVisible: !!download, downloadTop: download?.getBoundingClientRect().top,
      })
    })
    return frames
  } finally {
    root.unmount()
    host.remove()
    document.getElementById('root')?.removeAttribute('hidden')
  }
}
