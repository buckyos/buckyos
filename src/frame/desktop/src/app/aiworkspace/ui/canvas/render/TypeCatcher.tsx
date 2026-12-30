/* The field that has the focus while a Block that takes typing is selected but not open. A browser hands a key to an
 * input method only when a field had the focus before it: without one, the first letter of a Chinese word went into the
 * text as a letter. Words come out of here whole; a key that writes nothing goes on to the canvas as if there were no
 * field. */

import { useEffect, useRef, useState } from 'react'
import { isEditableTarget } from '../../../../../transfer'
import { inFront, useWorkspaceWindow } from '../../window'

export const TYPE_CATCHER = '[data-type-catcher]'

export function TypeCatcher({ label, idle, onText }: {
  label: string
  /** No editor is being opened: the field takes the focus. Else it only keeps what it has. */
  idle: boolean
  onText: (text: string) => void
}) {
  const ref = useRef<HTMLTextAreaElement>(null)
  const windowId = useWorkspaceWindow()
  const [composing, setComposing] = useState(false)

  useEffect(() => {
    const area = ref.current
    const frame = area?.parentElement
    if (!idle || !area || !frame) return
    const take = () => {
      const active = document.activeElement
      if (inFront(windowId) && (!active || (active.contains(area) && !isEditableTarget(active)))) area.focus({ preventScroll: true })
    }
    const later = () => { window.setTimeout(take, 0) }
    take()
    window.addEventListener('pointerup', later, true)
    return () => window.removeEventListener('pointerup', later, true)
  }, [idle, windowId])

  useEffect(() => {
    const area = ref.current
    if (!area) return
    const onKey = (event: KeyboardEvent) => {
      event.stopPropagation()
      if (event.isComposing || event.key === 'Process' || event.key === 'Dead' || event.key === 'Unidentified') return
      const { key, code, repeat, ctrlKey, metaKey, shiftKey, altKey } = event
      const passed = new KeyboardEvent('keydown', { key, code, repeat, ctrlKey, metaKey, shiftKey, altKey, bubbles: true, cancelable: true })
      if (!area.parentElement?.dispatchEvent(passed) || (key === ' ' && !ctrlKey && !metaKey)) event.preventDefault()
    }
    area.addEventListener('keydown', onKey)
    return () => area.removeEventListener('keydown', onKey)
  }, [])

  const flush = () => {
    const area = ref.current
    if (!area?.value) return
    const text = area.value
    area.value = ''
    onText(text)
  }
  return (
    <textarea ref={ref} className="aiws-type-catcher" data-type-catcher="" data-composing={composing || undefined} rows={1} tabIndex={-1} aria-label={label} autoComplete="off" autoCapitalize="off" spellCheck={false}
      onCompositionStart={() => setComposing(true)} onCompositionEnd={() => { setComposing(false); flush() }}
      onInput={(event) => { if (!(event.nativeEvent as InputEvent).isComposing) flush() }} />
  )
}
