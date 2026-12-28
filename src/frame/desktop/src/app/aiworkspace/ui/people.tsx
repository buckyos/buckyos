/* eslint-disable react-refresh/only-export-components -- people's faces, their picker and the hook that names them */
/* People in a table (待办与日历 TODO T3): a `person` field holds principals. Here they get a name (the Zone's
 * directory), a face (the initial on a hue of the principal, the same face as in the avatar stack) and a picker to
 * choose them from the people the workspace can be shared with (`ws.list_subjects`). */

import { useMemo, useState, type CSSProperties } from 'react'
import { ObjectImage } from '../../../presentation/ObjectIcon'
import { Check } from 'lucide-react'
import { PERSON_OVERLAP } from '@controls/projection'
import { useAiwsText } from '../useAiwsText'
import { hueStyle, initial } from './framework/faces'
import { useDirectory } from './permissions/aclData'
import { personName } from './values'
import './people.css'

export interface Person { id: string; name: string; kind: string }

export interface People {
  /** Who can be chosen: the Zone's users, Agents and known guests (no groups). Empty for a guest of a public link. */
  candidates: Person[]
  nameOf(id: string, authored?: string | null): string
  avatar(id: string): string | undefined
}

export function usePeople(): People {
  const directory = useDirectory()
  return useMemo(() => {
    const names = new Map<string, string>()
    const candidates: Person[] = []
    for (const s of directory.candidates) {
      if (s.kind === 'group' || s.subject.startsWith('group:')) continue
      const name = s.name?.trim() || directory.userName(s.subject) || personName(s.subject)
      names.set(s.subject, name)
      candidates.push({ id: s.subject, name, kind: s.kind })
    }
    return {
      candidates, avatar: directory.avatar,
      nameOf: (id: string, authored?: string | null) => authored?.trim() || names.get(id) || directory.userName(id) || personName(id),
    }
  }, [directory])
}

export function FaceImage({ id, people, name }: { id: string; people: People; name?: string }) {
  return <ObjectImage icons={[people.avatar(id)]} className="aiws-avatar-img" fallback={initial(name || people.nameOf(id))} />
}

/** People as overlapping faces: the first `max`, then `+N`. With `names`, one person's name follows their face. */
export function Faces({ ids, people, max = 3, size = 20, names }: { ids: readonly string[]; people: People; max?: number; size?: number; names?: boolean }) {
  if (ids.length === 0) return null
  const shown = ids.slice(0, max)
  const all = ids.map((id) => people.nameOf(id)).join(', ')
  return (
    <span className="aiws-faces" data-testid="aiws-faces" data-count={ids.length} title={all} aria-label={all}
      style={{ '--aiws-face-size': `${size}px`, '--aiws-face-overlap': `${PERSON_OVERLAP}px` } as CSSProperties}>
      {shown.map((id) => <span key={id} className="aiws-face" style={hueStyle(id)} data-principal={id} aria-hidden="true"><FaceImage id={id} people={people} /></span>)}
      {ids.length > max && <span className="aiws-face-more" aria-hidden="true">+{ids.length - max}</span>}
      {names && ids.length === 1 && <span className="aiws-face-name">{people.nameOf(ids[0])}</span>}
    </span>
  )
}

export interface PeoplePickerProps {
  value: readonly string[]
  /** Several people may be chosen (a `multiple` person field); otherwise choosing one closes the picker. */
  multiple?: boolean
  people: People
  onChange: (value: string[]) => void
  /** After a single choice (or "nobody"). */
  onDone?: () => void
}

/** The list people are chosen from: a search box over the candidates, the chosen ones ticked, and people already in
 * the value who are no candidates (someone who left) still listed so they can be taken off. */
export function PeoplePicker({ value, multiple, people, onChange, onDone }: PeoplePickerProps) {
  const { t } = useAiwsText()
  const [query, setQuery] = useState('')
  const listed = useMemo(() => {
    const known = new Set(people.candidates.map((p) => p.id))
    const extra = value.filter((id) => !known.has(id)).map((id) => ({ id, name: people.nameOf(id), kind: 'user' }))
    const q = query.trim().toLowerCase()
    return [...extra, ...people.candidates].filter((p) => !q || p.name.toLowerCase().includes(q) || p.id.toLowerCase().includes(q))
  }, [people, value, query])
  const toggle = (id: string) => {
    if (!multiple) { onChange(value.includes(id) ? [] : [id]); onDone?.(); return }
    onChange(value.includes(id) ? value.filter((v) => v !== id) : [...value, id])
  }
  return (
    <div className="aiws-people-picker" data-testid="aiws-people-picker">
      {people.candidates.length > 6 && (
        <input type="search" className="aiws-people-search" value={query} placeholder={t('aiworkspace.people.search')} aria-label={t('aiworkspace.people.search')} onChange={(event) => setQuery(event.target.value)} />
      )}
      <ul role="listbox" aria-multiselectable={multiple || undefined} aria-label={t('aiworkspace.people.pick')}>
        {value.length > 0 && (
          <li><button type="button" role="option" aria-selected={false} className="aiws-people-option is-none" data-testid="aiws-people-none" onClick={() => { onChange([]); onDone?.() }}>{t('aiworkspace.people.nobody')}</button></li>
        )}
        {listed.map((p) => {
          const on = value.includes(p.id)
          return (
            <li key={p.id}>
              <button type="button" role="option" aria-selected={on} className={`aiws-people-option${on ? ' is-on' : ''}`} data-testid="aiws-people-option" data-principal={p.id} onClick={() => toggle(p.id)}>
                <span className="aiws-face" style={hueStyle(p.id)} aria-hidden="true"><FaceImage id={p.id} people={people} /></span>
                <span className="aiws-people-name">{p.name}</span>
                {p.kind === 'agent' && <span className="aiws-people-kind">{t('aiworkspace.people.agent')}</span>}
                {p.kind === 'external' && <span className="aiws-people-kind">{t('aiworkspace.people.guest')}</span>}
                {on && <Check size={14} aria-hidden="true" />}
              </button>
            </li>
          )
        })}
      </ul>
      {listed.length === 0 && <div className="aiws-muted aiws-people-empty">{people.candidates.length === 0 ? t('aiworkspace.people.unavailable') : t('aiworkspace.people.noMatch')}</div>}
    </div>
  )
}
