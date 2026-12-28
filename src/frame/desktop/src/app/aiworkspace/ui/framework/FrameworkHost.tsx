/* What the framework keeps for the whole open Workspace, whatever the view (canvas, data mode, a show, a control's own
 * page): this window's presence registration (K2: the others see it from the moment the Workspace opens), and the
 * customize dialog asked for by "视图 ▸ 自定义工具栏…" or App mode's ⋯ (UI 框架 PRD §4.6), the cover dialog of
 * "工作区 ▸ 设置封面…" (§9.2, Q37), the print dialogs (打印 TODO T4, T6), the Agent's panel, the data source request of "协作" (C2-1, B4-6), and what another App
 * shared with the Workspace with its settings dialog. Mounted once by the shell. */

import { useEffect, useState } from 'react'
import { useStore } from '../../state/hooks'
import { WorkspaceCoverHost } from '../cover/CoverDialog'
import { CustomizeDialog } from '../customize/CustomizeDialog'
import { JarvisHost } from '../jarvis/JarvisPanel'
import { PrintHost } from '../print/PrintDialog'
import { ShareReceiver } from '../share/ShareReceiver'
import { ShareTargetsHost } from '../share/ShareTargetsDialog'
import { CommandRunsHost } from '../wish/CommandRunsHost'
import { DataSourceRequestHost } from '../sources/DataSourceRequestDialog'
import { onCustomizeRequest } from './appMode'
import { PresenceKeeper } from './members'

export function FrameworkHost() {
  const store = useStore()
  const [customizing, setCustomizing] = useState(false)
  useEffect(() => onCustomizeRequest(store, () => setCustomizing(true)), [store])
  return (
    <>
      <PresenceKeeper />
      {customizing && <CustomizeDialog onClose={() => setCustomizing(false)} />}
      <WorkspaceCoverHost />
      <PrintHost />
      <JarvisHost />
      <DataSourceRequestHost />
      <CommandRunsHost />
      <ShareTargetsHost />
      <ShareReceiver />
    </>
  )
}
