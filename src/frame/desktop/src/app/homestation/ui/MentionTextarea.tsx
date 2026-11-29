import clsx from 'clsx'
import { useCallback, useRef, useState, type CSSProperties, type KeyboardEvent, type TextareaHTMLAttributes } from 'react'
import type { UseFormRegisterReturn } from 'react-hook-form'
import { useI18n } from '../../../i18n/provider'
import type { IdentityView } from '../datamodel/types'
import type { Did } from '../protocol/feed'
import { useHomeStationStore } from '../store/context'
import { MENTION_QUERY, mentionCandidates, type MentionPick } from './mentions'
import { Avatar } from './primitives'

export function MentionMenu({ people, active, onPick, onHover, style, testId = 'hs-mention-menu' }: { people: (IdentityView & { did: Did })[]; active: number; onPick: (person: IdentityView & { did: Did }) => void; onHover: (index: number) => void; style?: CSSProperties; testId?: string }) {
  const { t } = useI18n()
  return (
    <ul className="hs-caret-menu" role="listbox" aria-label={t('homestation.compose.mention.label', 'Mention someone')} style={style} data-testid={testId}>
      {people.map((person, index) => (
        <li key={person.did} role="option" aria-selected={index === active}>
          <button
            type="button"
            className={clsx('hs-caret-menu-item', index === active && 'is-active')}
            onMouseDown={event => event.preventDefault()}
            onMouseEnter={() => onHover(index)}
            onClick={() => onPick(person)}
            data-testid="hs-mention-option"
          >
            <Avatar identity={person} size={24} />
            <span className="min-w-0 flex-1 truncate">{person.name}</span>
          </button>
        </li>
      ))}
    </ul>
  )
}

type Props = Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, 'name' | 'onChange' | 'onBlur'> & {
  field: UseFormRegisterReturn
  onMention: (person: MentionPick) => void
  wrapperClassName?: string
}

/** A textarea of a form (`register` field) where `@` offers people to mention: contacts, people you follow, recent ones. */
export function MentionTextarea({ field, onMention, wrapperClassName, onKeyDown, ...rest }: Props) {
  const store = useHomeStationStore()
  const local = useRef<HTMLTextAreaElement | null>(null)
  const [query, setQuery] = useState<{ from: number; text: string } | null>(null)
  const [active, setActive] = useState(0)
  const people = query ? mentionCandidates(store.peekPeople(), query.text) : []

  const track = useCallback((element: HTMLTextAreaElement) => {
    const caret = element.selectionStart
    if (caret !== element.selectionEnd) return setQuery(null)
    const match = MENTION_QUERY.exec(element.value.slice(Math.max(0, caret - 40), caret))
    setQuery(match ? { from: caret - match[1].length - 1, text: match[1] } : null)
    setActive(0)
  }, [])

  const pick = (person: MentionPick) => {
    const element = local.current
    if (!element || !query) return
    element.setRangeText(`@${person.name} `, query.from, element.selectionStart, 'end')
    void field.onChange({ type: 'change', target: element })
    onMention({ did: person.did, name: person.name })
    setQuery(null)
    element.focus({ preventScroll: true })
  }

  const keys = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (query && people.length && !event.nativeEvent.isComposing) {
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault()
        setActive(index => (index + (event.key === 'ArrowDown' ? 1 : people.length - 1)) % people.length)
        return
      }
      if (event.key === 'Enter' || event.key === 'Tab') {
        event.preventDefault()
        pick(people[Math.min(active, people.length - 1)])
        return
      }
      if (event.key === 'Escape') {
        event.preventDefault()
        event.stopPropagation()
        setQuery(null)
        return
      }
    }
    onKeyDown?.(event)
  }

  return (
    <div className={clsx('relative', wrapperClassName)}>
      <textarea
        {...rest}
        name={field.name}
        ref={element => {
          local.current = element
          field.ref(element)
        }}
        onChange={event => {
          void field.onChange(event)
          track(event.target)
        }}
        onBlur={event => {
          void field.onBlur(event)
          window.setTimeout(() => setQuery(null), 120)
        }}
        onKeyDown={keys}
        onKeyUp={event => { if (event.key === 'ArrowLeft' || event.key === 'ArrowRight' || event.key === 'Home' || event.key === 'End') track(event.currentTarget) }}
        onClick={event => track(event.currentTarget)}
        aria-autocomplete="list"
        aria-expanded={!!query && people.length > 0}
      />
      {query && people.length ? <MentionMenu people={people} active={active} onHover={setActive} onPick={pick} style={{ top: '100%', left: 0 }} /> : null}
    </div>
  )
}
