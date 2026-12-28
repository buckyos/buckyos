import { useSyncExternalStore } from 'react'
import { useStore } from '../../state/hooks'
import { DevicePublishDialog } from './DevicePublishDialog'
import { DeviceRunDialog } from './DeviceRunDialog'
import { deviceDialogsOf } from './deviceRuns'

export function DeviceRunsHost() {
  const store = useStore()
  const dialogs = deviceDialogsOf(store)
  const publish = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.publish)
  const run = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.run)
  return (
    <>
      {publish && <DevicePublishDialog key={publish} wishId={publish} />}
      {run && <DeviceRunDialog key={run.id} request={run} />}
    </>
  )
}
