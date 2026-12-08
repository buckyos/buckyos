/* ── The actions on an item: its "more" menu on a card or a detail page, the title row's menu on a phone ── */

import {
  BellOff,
  Copy,
  ExternalLink,
  Eye,
  EyeOff,
  Globe,
  History,
  Import,
  Lock,
  Pencil,
  Share2,
  Tags,
  ThumbsDown,
  Trash2,
  UsersRound,
} from 'lucide-react'
import { useMemo } from 'react'
import { useWindowDialog } from '../../../desktop/windows/dialogs'
import { useI18n } from '../../../i18n/provider'
import { importableItems, importToAiws, useAiwsImportWay } from '../../../components/aiwsImport'
import { useItemActions } from '../actions'
import { postImportItems } from '../media'
import type { CardView } from '../datamodel/types'
import { useHsNav } from '../navContext'
import { useHomeStationStore } from '../store/context'
import type { MenuItemSpec } from '../ui/Popover'
import type { PageMenuAction } from '../ui/primitives'
import { ReasonDetail } from './ReasonDetail'
import { TagDetail } from './parts'

/** The actions on an item, as its "more" menu lists them. */
export function useItemMenuItems(view: CardView, allowOwnerActions = true): MenuItemSpec[] {
  const { t } = useI18n()
  const store = useHomeStationStore()
  const actions = useItemActions()
  const dialog = useWindowDialog()
  const nav = useHsNav()
  const aiwsWay = useAiwsImportWay()
  return useMemo(() => {
    const { item, reading, personal } = view
    const list: MenuItemSpec[] = []
    const entry = item.entry
    if (item.isOwn && allowOwnerActions && entry && entry.state !== 'withdrawn' && !item.isPrivateCapture) {
      if (item.object.kind === 'post' ? !item.object.wraps || !!item.object.content : item.object.comment_type === 'text' || item.object.comment_type === 'quote') {
        list.push({ id: 'edit', label: t('homestation.menu.edit', 'Edit (publish a new version)'), icon: <Pencil size={16} />, onSelect: () => void actions.edit(view) })
      }
      list.push({ id: 'audience', label: t('homestation.menu.audience', 'Change audience'), icon: <UsersRound size={16} />, onSelect: () => void actions.changeAudience(entry.entry, item.audience.spec) })
      list.push({ id: 'withdraw', label: t('homestation.menu.withdraw', 'Withdraw'), hint: t('homestation.menu.withdrawHint', 'Copies already delivered can’t be recalled'), icon: <Trash2 size={16} />, danger: true, onSelect: () => void actions.withdraw(entry.entry) })
    }
    if (entry && entry.versionCount > 1) {
      list.push({ id: 'versions', label: t('homestation.menu.versions', 'Edit history'), hint: t('homestation.menu.versionsHint', '{{n}} versions', { n: entry.versionCount }), icon: <History size={16} />, testId: 'hs-menu-versions', onSelect: () => nav.navigate({ name: 'versions', objId: item.objId }) })
    }
    if (item.isPrivateCapture) {
      list.push(view.sharedAs
        ? { id: 'shared', label: t('homestation.menu.alreadyShared', 'Already shared to your homepage'), icon: <Share2 size={16} />, disabled: true, onSelect: () => {} }
        : { id: 'share', label: t('homestation.menu.quoteShare', 'Quote repost to my homepage'), hint: t('homestation.menu.quoteShareHint', 'With your own words; the full text stays private unless you add it'), icon: <Share2 size={16} />, onSelect: () => void actions.shareCapture(view) })
    }
    const ownReading = reading?.reason.code === 'own'
    if (reading && !ownReading) {
      list.push({
        id: 'why',
        label: t('homestation.menu.why', 'Why am I seeing this?'),
        icon: <Eye size={16} />,
        onSelect: () => void dialog.open({ title: t('homestation.reason.title', 'Why you’re seeing this'), size: 'sm', renderBody: () => <div className="hs-root"><ReasonDetail view={view} /></div> }),
      })
    }
    if (!item.isOwn && item.publisher.kind === 'person' && item.publisher.did) {
      const did = item.publisher.did
      list.push({ id: 'mute', label: t('homestation.menu.mutePerson', 'Don’t show {{name}}', { name: item.publisher.name }), hint: t('homestation.menu.muteHint', 'Keeps following and friendship; nobody is notified'), icon: <BellOff size={16} />, onSelect: () => void actions.mute({ kind: 'person', did, name: item.publisher.name }) })
      for (const group of store.peekGroups().filter(entry => entry.members.includes(did))) {
        list.push({ id: `mute-${group.id}`, label: t('homestation.menu.muteGroup', 'Don’t show the group “{{name}}”', { name: group.name }), icon: <EyeOff size={16} />, onSelect: () => void actions.mute({ kind: 'group', groupId: group.id, name: group.name }) })
      }
    }
    if (reading && !ownReading) {
      list.push({ id: 'less', label: t('homestation.menu.lessLike', 'Show less like this'), icon: <ThumbsDown size={16} />, onSelect: () => void actions.lessLike(view) })
      if (reading.effectiveTags.length > 0) {
        list.push({
          id: 'tags',
          label: t('homestation.menu.correctTags', 'Correct tags…'),
          icon: <Tags size={16} />,
          onSelect: () => void dialog.open({
            title: t('homestation.menu.correctTags', 'Correct tags…'),
            size: 'md',
            renderBody: controls => (
              <div className="hs-root divide-y divide-[var(--hs-line)]">
                {reading.effectiveTags.map(tag => <TagDetail key={`${tag.tag}-${tag.source}`} tag={tag} objId={item.objId} onClose={() => controls.dismiss()} />)}
              </div>
            ),
          }),
        })
      }
    }
    if (personal?.bookmark.on) {
      list.push(personal.bookmark.visibility === 'private'
        ? { id: 'bookmark-public', label: t('homestation.menu.bookmarkPublic', 'Make bookmark public'), hint: t('homestation.menu.bookmarkPublicHint', 'Publishes a public bookmark signed by you'), icon: <Globe size={16} />, disabled: item.isPrivateCapture, onSelect: () => void actions.setBookmarkPublic(view, true) }
        : { id: 'bookmark-private', label: t('homestation.menu.bookmarkPrivate', 'Make bookmark private'), icon: <Lock size={16} />, onSelect: () => void actions.setBookmarkPublic(view, false) })
    }
    // the post's files into AI Workspace (TODO aiws-import-quick-entry §3): read here, as Preview reads them
    const importItems = aiwsWay ? importableItems(postImportItems(item), aiwsWay) : []
    if (importItems.length) list.push({ id: 'import-aiws', label: t('delivery.importAiws', 'Import to AI Workspace…'), icon: <Import size={16} />, testId: 'hs-menu-import-aiws', onSelect: () => { importToAiws(importItems) } })
    const original = item.object.link ?? item.object.source?.original_url
    if (original) list.push({ id: 'original', label: t('homestation.menu.original', 'View original'), hint: original, icon: <ExternalLink size={16} />, onSelect: () => actions.openLink(original) })
    list.push({ id: 'copy', label: t('homestation.menu.copyId', 'Copy object ID'), hint: item.objId, icon: <Copy size={16} />, onSelect: () => void actions.copyObjId(item.objId) })
    return list
  }, [actions, aiwsWay, allowOwnerActions, dialog, nav, store, t, view])
}

/** Icons of the title row's menu (`src/desktop/headerIcons.tsx`) for the items that have one there. */
const headerIcons: Record<string, string> = { edit: 'edit', withdraw: 'delete', share: 'share', why: 'info', original: 'open', copy: 'copy' }

/** The item's actions for the phone's title row (`PageHeader` `menu`); an action that cannot be taken is left out. */
export function itemMenuActions(items: MenuItemSpec[]): PageMenuAction[] {
  return items.filter(item => !item.disabled).map(item => ({ id: item.id, label: item.label, icon: headerIcons[item.id], danger: item.danger, run: item.onSelect }))
}
