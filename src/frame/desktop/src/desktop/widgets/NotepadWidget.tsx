import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { useI18n } from '../../i18n/provider'
import type { DesktopWidgetProps } from './types'

/**
 * A sticky note. A tap or click puts the caret in it; it saves itself when it loses the focus (and when the page
 * is hidden, so a phone switching apps keeps what was written). The text is the `.widget` file's `text`
 * (models/desktopFolder.ts).
 */
export function NotepadWidget({ item, onUpdateConfig }: DesktopWidgetProps) {
  const { t } = useI18n()
  const contentId = useId()
  const stored = String(item.config.text ?? '')
  /** The text being written; null when the note is not being edited. */
  const [draft, setDraft] = useState<string | null>(null)
  const textareaRef = useRef<HTMLTextAreaElement | null>(null)
  /** The text last saved from this edit, so a blur after a page hide does not write it twice. */
  const savedRef = useRef(stored)
  const draftRef = useRef<string | null>(null)
  const saveRef = useRef<() => void>(() => {})

  useLayoutEffect(() => {
    saveRef.current = () => {
      const text = draftRef.current
      if (text === null || text === savedRef.current) return
      savedRef.current = text
      onUpdateConfig(item.id, { text })
    }
  })

  const editing = draft !== null

  useEffect(() => {
    if (!editing) return
    const textarea = textareaRef.current
    if (textarea) {
      textarea.focus()
      textarea.setSelectionRange(textarea.value.length, textarea.value.length)
    }
    const saveWhenHidden = () => {
      if (document.visibilityState === 'hidden') saveRef.current()
    }
    const save = () => saveRef.current()
    document.addEventListener('visibilitychange', saveWhenHidden)
    window.addEventListener('pagehide', save)
    return () => {
      document.removeEventListener('visibilitychange', saveWhenHidden)
      window.removeEventListener('pagehide', save)
    }
  }, [editing])

  // Removed while being edited (the page turned, the desktop reloaded): what was written is still saved.
  useEffect(() => () => saveRef.current(), [])

  const startEditing = () => {
    savedRef.current = stored
    draftRef.current = stored
    setDraft(stored)
  }

  const finishEditing = () => {
    saveRef.current()
    draftRef.current = null
    setDraft(null)
  }

  const shown = draft ?? stored
  const surface = 'cp-notepad h-full w-full rounded-[15px] bg-[color:var(--cp-note-bg)] p-4 text-left text-[13px] leading-5 text-[color:var(--cp-note-text)]'

  if (!editing) {
    return (
      <button
        type="button"
        data-testid={`notepad-preview-${item.id}`}
        // A short name; the note itself is the description (it mentions app names, which other buttons carry).
        aria-label={t('widgets.editNote', 'Edit note')}
        aria-describedby={contentId}
        onClick={startEditing}
        className={`${surface} flex flex-col`}
      >
        <span
          id={contentId}
          className={`block min-h-0 flex-1 overflow-hidden whitespace-pre-wrap break-words ${shown.trim() ? '' : 'text-[color:var(--cp-note-muted)]'}`}
        >
          {shown.trim() ? shown : t('widgets.notesPlaceholder')}
        </span>
      </button>
    )
  }

  return (
    <textarea
      ref={textareaRef}
      value={shown}
      onChange={(event) => {
        draftRef.current = event.target.value
        setDraft(event.target.value)
      }}
      onBlur={finishEditing}
      onKeyDown={(event) => {
        if (event.key === 'Escape') event.currentTarget.blur()
      }}
      data-testid={`notepad-editor-${item.id}`}
      aria-label={t('widgets.editNote', 'Edit note')}
      placeholder={t('widgets.notesPlaceholder')}
      // The tile takes no text selection or touch panning (launcherGesture.ts) and a swipe turns the page; in the
      // note's own text a finger selects and scrolls.
      className={`widget-interactive swiper-no-swiping ${surface} block resize-none select-text touch-auto border-0 outline-none placeholder:text-[color:var(--cp-note-muted)]`}
    />
  )
}
