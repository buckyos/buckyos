/* Who, where and the status of this post (F5, F7): people and places become `person:` / `place:` tags, topics stay
 * plain tags; the status is a short text carried by this post only. Places are typed by the author — the location of
 * a photo is never sent anywhere (a city lookup would need offline data the owner hasn't approved yet). */

import { CircleDot, Hash, MapPin, UserRound, X } from 'lucide-react'
import { useId, useState, type ReactNode } from 'react'
import { useI18n } from '../../../i18n/provider'
import { ndn } from 'buckyos'
import { dimensionTag, TAG_LIMITS, type TagDimension } from '../protocol/feed'
import type { HomeStationStore } from '../store/types'
import { useStoreSelector } from '../store/context'

export type DetailField = TagDimension | 'status'

const selectPeople = (store: HomeStationStore) => store.peekPeople()
const selectTopics = (store: HomeStationStore) => store.peekTopics()

const ICONS: Record<DetailField, ReactNode> = {
  person: <UserRound size={14} />,
  place: <MapPin size={14} />,
  topic: <Hash size={14} />,
  status: <CircleDot size={14} />,
}

function TagEntry({ dimension, tags, onAdd, onClose, idPrefix }: { dimension: TagDimension; tags: string[]; onAdd: (tag: string) => void; onClose: () => void; idPrefix: string }) {
  const { t } = useI18n()
  const people = useStoreSelector(selectPeople)
  const topics = useStoreSelector(selectTopics)
  const [value, setValue] = useState('')
  const listId = useId()
  const used = new Set(tags.filter(tag => ndn.feedTagDimension(tag) === dimension).map(ndn.feedTagValue))
  const full = used.size >= TAG_LIMITS[dimension]
  const suggestions = dimension === 'person' ? people.map(person => person.name) : dimension === 'topic' ? [...new Set(topics.flatMap(topic => [topic.name, ...topic.tags]))] : []
  const label = dimension === 'person' ? t('homestation.compose.people.add', 'Add a person') : dimension === 'place' ? t('homestation.compose.place.add', 'Add a place') : t('homestation.compose.topic.add', 'Add a topic')
  const placeholder = dimension === 'person' ? t('homestation.compose.people.placeholder', 'Who’s in it or talked about — any name') : dimension === 'place' ? t('homestation.compose.place.placeholder', 'City or landmark') : t('homestation.compose.topic.placeholder', 'A topic')
  const commit = () => {
    const text = value.trim().slice(0, ndn.FEED_MAX_TAG_CHARS - (dimension === 'topic' ? 0 : dimension.length + 1))
    if (!text || full) return
    if (!used.has(text)) onAdd(dimensionTag(dimension, text))
    setValue('')
  }
  return (
    <div className="mt-2 flex items-center gap-2">
      <input
        className="hs-input"
        autoFocus
        value={value}
        list={suggestions.length ? listId : undefined}
        disabled={full}
        placeholder={full ? t('homestation.compose.tagsFull', 'That’s the most this post can carry') : placeholder}
        aria-label={label}
        onChange={event => setValue(event.target.value)}
        onKeyDown={event => {
          if (event.key === 'Enter' || (event.key === ',' && dimension !== 'place')) {
            event.preventDefault()
            commit()
          } else if (event.key === 'Escape') onClose()
        }}
        data-testid={`${idPrefix}-${dimension}-input`}
      />
      {suggestions.length ? <datalist id={listId}>{suggestions.filter(name => !used.has(name)).slice(0, 50).map(name => <option key={name} value={name} />)}</datalist> : null}
      <button type="button" className="hs-btn is-small" disabled={full || !value.trim()} onClick={commit} data-testid={`${idPrefix}-${dimension}-add`}>{t('homestation.compose.add', 'Add')}</button>
    </div>
  )
}

export function PostDetails({ tags, onTags, status, onStatus, idPrefix, open, onOpen }: {
  tags: string[]
  onTags: (tags: string[]) => void
  status: string
  onStatus: (text: string) => void
  idPrefix: string
  open: DetailField | null
  onOpen: (field: DetailField | null) => void
}) {
  const { t } = useI18n()
  const chips = tags.map(tag => ({ tag, dimension: ndn.feedTagDimension(tag), value: ndn.feedTagValue(tag) }))
  const order: Record<TagDimension, number> = { person: 0, place: 1, topic: 2 }
  chips.sort((left, right) => order[left.dimension] - order[right.dimension])
  const kindLabel = (dimension: TagDimension) => (dimension === 'person' ? t('homestation.compose.people.label', 'Person') : dimension === 'place' ? t('homestation.compose.place.label', 'Place') : t('homestation.compose.topic.label', 'Topic'))
  return (
    <div data-testid={`${idPrefix}-details`}>
      {chips.length ? (
        <ul className="mt-3 flex flex-wrap gap-2" aria-label={t('homestation.compose.detailsLabel', 'People, places and topics')}>
          {chips.map(chip => (
            <li key={chip.tag} className="hs-compose-tag" data-dimension={chip.dimension} data-testid="hs-publish-tag">
              <span className="sr-only">{kindLabel(chip.dimension)}: </span>
              {ICONS[chip.dimension]}
              <span className="min-w-0 truncate">{chip.value}</span>
              <button type="button" aria-label={t('homestation.compose.removeTag', 'Remove {{name}}', { name: chip.value })} onClick={() => onTags(tags.filter(tag => tag !== chip.tag))}><X size={12} /></button>
            </li>
          ))}
        </ul>
      ) : null}
      {open === 'person' || open === 'place' || open === 'topic' ? <TagEntry dimension={open} tags={tags} idPrefix={idPrefix} onClose={() => onOpen(null)} onAdd={tag => onTags([...tags, tag])} /> : null}
      {open === 'status' ? (
        <div className="mt-2 flex items-center gap-2">
          <input
            className="hs-input"
            autoFocus
            value={status}
            maxLength={40}
            placeholder={t('homestation.compose.status.placeholder', 'Swimming, at work… (up to 40 characters)')}
            aria-label={t('homestation.compose.status.label', 'Status for this post')}
            onChange={event => onStatus(event.target.value)}
            onKeyDown={event => { if (event.key === 'Enter' || event.key === 'Escape') { event.preventDefault(); onOpen(null) } }}
            data-testid={`${idPrefix}-status-input`}
          />
          {status ? <button type="button" className="hs-btn is-small" onClick={() => { onStatus(''); onOpen(null) }}>{t('homestation.compose.status.clear', 'No status')}</button> : null}
        </div>
      ) : null}
    </div>
  )
}

export function DetailButtons({ open, onOpen, idPrefix }: { open: DetailField | null; onOpen: (field: DetailField | null) => void; idPrefix: string }) {
  const { t } = useI18n()
  const buttons: { field: DetailField; label: string }[] = [
    { field: 'person', label: t('homestation.compose.people.button', 'People') },
    { field: 'place', label: t('homestation.compose.place.button', 'Place') },
    { field: 'topic', label: t('homestation.compose.topic.button', 'Topics') },
    { field: 'status', label: t('homestation.compose.status.button', 'Status') },
  ]
  return (
    <>
      {buttons.map(button => (
        <button key={button.field} type="button" className="hs-icon-btn" aria-pressed={open === button.field} aria-label={button.label} title={button.label} onClick={() => onOpen(open === button.field ? null : button.field)} data-testid={`${idPrefix}-${button.field}`}>
          {ICONS[button.field]}
        </button>
      ))}
    </>
  )
}

/** A photo carried its location: say it was removed, and let the author write the place instead. */
export function PlaceOffer({ kept, onAdd, onDismiss }: { kept: boolean; onAdd: (place: string) => void; onDismiss: () => void }) {
  const { t } = useI18n()
  const [value, setValue] = useState('')
  return (
    <div className="hs-note mt-3 flex-col items-stretch" role="status" data-testid="hs-publish-place-offer" data-kept={kept ? 'true' : 'false'}>
      <div className="flex items-start gap-2">
        <MapPin size={16} className="mt-[2px] flex-shrink-0" />
        <span className="min-w-0 flex-1">
          {kept
            ? t('homestation.compose.locationKept', 'This file records where it was taken. Its location is left out of the post’s details, but the original file still contains it — this browser can’t remove it from this format.')
            : t('homestation.compose.locationRemoved', 'This photo recorded where it was taken. The location was removed before uploading.')}
          {' '}
          {t('homestation.compose.placeQuestion', 'Add a place?')}
        </span>
        <button type="button" className="hs-compose-remove" aria-label={t('homestation.compose.dismiss', 'Dismiss')} onClick={onDismiss}><X size={14} /></button>
      </div>
      <div className="mt-2 flex items-center gap-2">
        <input className="hs-input" value={value} maxLength={60} placeholder={t('homestation.compose.place.placeholder', 'City or landmark')} aria-label={t('homestation.compose.place.add', 'Add a place')} onChange={event => setValue(event.target.value)} onKeyDown={event => { if (event.key === 'Enter') { event.preventDefault(); if (value.trim()) onAdd(value.trim()) } }} data-testid="hs-publish-place-offer-input" />
        <button type="button" className="hs-btn is-small" disabled={!value.trim()} onClick={() => onAdd(value.trim())} data-testid="hs-publish-place-offer-add">{t('homestation.compose.add', 'Add')}</button>
      </div>
    </div>
  )
}
