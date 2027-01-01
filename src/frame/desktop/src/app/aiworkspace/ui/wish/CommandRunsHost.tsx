import { useSyncExternalStore } from 'react'
import { useStore } from '../../state/hooks'
import { CommandGrantsDialog } from './CommandGrantsDialog'
import { CommandRunDialog } from './CommandRunDialog'
import { commandDialogsOf } from './commandRuns'
import { UiMacroHost } from '../uimacro/UiMacroHost'

export function CommandRunsHost() {
  const store = useStore()
  const dialogs = commandDialogsOf(store)
  const grants = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.grants)
  const run = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.run)
  return (
    <>
      {grants && <CommandGrantsDialog />}
      {run && <CommandRunDialog key={run.id} request={run} />}
      <UiMacroHost />
    </>
  )
}
