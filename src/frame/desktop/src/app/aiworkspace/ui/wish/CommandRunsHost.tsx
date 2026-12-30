import { useSyncExternalStore } from 'react'
import { useStore } from '../../state/hooks'
import { CommandGrantsDialog } from './CommandGrantsDialog'
import { CommandPublishDialog } from './CommandPublishDialog'
import { CommandRunDialog } from './CommandRunDialog'
import { commandDialogsOf } from './commandRuns'
import { UiMacroHost } from '../uimacro/UiMacroHost'

export function CommandRunsHost() {
  const store = useStore()
  const dialogs = commandDialogsOf(store)
  const grants = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.grants)
  const publish = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.publish)
  const run = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.run)
  return (
    <>
      {publish && <CommandPublishDialog key={publish} wishId={publish} />}
      {grants && <CommandGrantsDialog {...grants} />}
      {run && <CommandRunDialog key={run.id} request={run} />}
      <UiMacroHost />
    </>
  )
}
