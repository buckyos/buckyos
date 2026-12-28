import { useEffect, useRef, useState } from 'react'
import { FolderSearch, Plus } from 'lucide-react'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useFilePicker } from '../shell/filePicker'
import type { useAct } from './pieces'
import { MATERIAL_ACCEPT } from './start'

export function MaterialPicker({ multiple = false, primary, busy, act, onPick }: {
  multiple?: boolean; primary?: boolean; busy: boolean; act: ReturnType<typeof useAct>['act']; onPick: (files: File[]) => Promise<void>
}) {
  const store = useStore()
  const { t } = useAiwsText()
  const picker = useFilePicker((message) => store.notify('error', message))
  const local = useRef<HTMLInputElement>(null)
  const [localOnly, setLocalOnly] = useState<boolean>()
  useEffect(() => {
    let live = true
    void store.session.outsider().then((outside) => { if (live) setLocalOnly(outside || Boolean(store.session.principal?.startsWith('did:'))) }, () => { if (live) setLocalOnly(true) })
    return () => { live = false }
  }, [store])
  const title = t(multiple ? 'aiworkspace.video.pickMedia' : 'aiworkspace.video.chooseAgain')
  const Icon = multiple ? Plus : FolderSearch
  const choose = () => {
    if (localOnly) { local.current?.click(); return }
    void act(async () => {
      const files = await picker.files({ multiple, accept: MATERIAL_ACCEPT, title })
      if (files?.length) await onPick(files)
    })
  }
  return <>
    <button type="button" className={primary ? 'is-primary' : undefined} disabled={busy || localOnly === undefined} data-testid={multiple ? 'aiws-video-pick' : 'aiws-video-choose-again'} onClick={choose}>
      <Icon size={17} aria-hidden="true" />{multiple && !localOnly ? t('aiworkspace.video.pickZone') : title}
    </button>
    {localOnly && <input ref={local} type="file" accept={MATERIAL_ACCEPT} multiple={multiple} hidden onChange={(e) => {
      const files = [...(e.target.files ?? [])]
      e.target.value = ''
      if (files.length) void act(() => onPick(files))
    }} />}
  </>
}
