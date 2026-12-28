import { useWorkspaceEvent } from '../window'
import { useCallback, useEffect, useId, useState, type KeyboardEvent as ReactKeyboardEvent } from 'react'
import FocusTrap from '@mui/material/Unstable_TrapFocus'
import { Check, Copy, Globe, Home, Link2, LockKeyhole, Users, X } from 'lucide-react'
import { describeError } from '../../api/session'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { entityLabel } from '../sources/dataOps'
import { Modal } from './dialogs'
import { useAcl, useAclRead, useAclRev } from '../permissions/aclData'
import { GUEST } from '../permissions/model'
import { PUBLIC_LINK_CAPABILITIES, shareLink, useShell } from './shellContext'
import { ShareEntries } from './ShareEntries'
import { applied, closingCanvas, closingWorkspace, missing, openedApart, openingCanvas, openingWorkspace, showing, visitorsRead } from './shareScope'
import { publishToHomeStation } from '../homestation/publish'

export function ShareDialog({ onClose }: { onClose: () => void }) {
  const store = useStore()
  const shell = useShell()
  const { t, list } = useAiwsText()
  const id = useId()
  const [tab, setTab] = useState('link')
  const [copied, setCopied] = useState<'copied' | 'manual' | null>(null)
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)
  const ownsEvent = useWorkspaceEvent()
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!ownsEvent(event)) return
      if (event.key !== 'Escape') return
      event.preventDefault()
      event.stopPropagation()
      onClose()
    }
    document.addEventListener('keydown', onKey, true)
    return () => document.removeEventListener('keydown', onKey, true)
  }, [ownsEvent, onClose])
  // what is shared: the canvas shown, or the whole Workspace (a manager chooses; a link of anyone else's names the canvas)
  const shownCanvas = shell.topMode === 'canvas' ? shell.activeSurface : null
  const [whole, setWhole] = useState(false)
  const canvas = whole ? null : shownCanvas
  const link = shareLink(store.session.info(), canvas)
  const canvasName = shownCanvas?.title ?? shownCanvas?.name ?? ''
  const where = canvas ? t('aiworkspace.shell.share.whereCanvas', { name: canvasName }) : t('aiworkspace.shell.share.whereWorkspace')
  const canManage = store.session.info().capabilities.includes('manage')
  // the public link (§8.3, 权限需求 §4.2): anonymous access on, and `@guest` allowed to read and comment — on the canvas
  // with what it shows, or on `/`
  const { api } = useAcl()
  const grants = useAclRead('all', api.all)
  const rules = grants.data?.entries ?? []
  const anonymous = grants.data?.anonymous === true
  const { outline } = store
  const workspaceOpen = anonymous && visitorsRead(rules, outline, null)
  const open = anonymous && visitorsRead(rules, outline, canvas?.entity_id ?? null)
  const shownId = canManage ? shownCanvas?.entity_id ?? null : null
  const parts = useLoad(useCallback(() => (shownId ? api.canvas(shownId) : Promise.resolve(null)), [shownId, api]), useAclRev())
  const shown = canvas ? parts.data?.shown ?? [] : []
  const unreadable = open && !workspaceOpen ? missing(rules, outline, GUEST, shown) : []
  // open to anyone by a rule of its own: still so whatever is done here, or (anonymous access off) as soon as it is on
  const apart = workspaceOpen || (!canvas && !anonymous) ? []
    : openedApart(applied(rules, closingWorkspace(rules, outline)), outline).filter((e) => !canvas || (e !== canvas.entity_id && e !== parts.data?.content && !shown.includes(e)))
  const names = (ids: readonly string[]) => {
    const labels = ids.map((e) => outline.get(e)).filter((e) => e && !e.deleted && !(e.system === 'surface_content' && e.surface_id && ids.includes(e.surface_id))).map((e) => entityLabel(e!))
    return labels.length > 6 ? `${list(labels.slice(0, 5))} +${labels.length - 5}` : list(labels)
  }
  const shownNames = names(shown.filter((e) => !unreadable.includes(e) && (!open || visitorsRead(rules, outline, e))))
  // the canvases first: what they show follows
  const isCanvas = (e: string) => outline.get(e)?.kind === 'surface'
  const apartNames = names([...apart.filter(isCanvas), ...apart.filter((e) => !isCanvas(e))])
  const publish = async () => {
    await api.setAll(canvas
      ? [...closingWorkspace(rules, outline), ...openingCanvas(rules, outline, GUEST, await api.canvas(canvas.entity_id), PUBLIC_LINK_CAPABILITIES)]
      : openingWorkspace(rules, PUBLIC_LINK_CAPABILITIES))
    if (!anonymous) await api.setAnonymous(true)
  }
  const include = async () => { if (canvas) await api.setAll(showing(rules, outline, GUEST, (await api.canvas(canvas.entity_id)).shown)) }
  // withdrawn: the canvas alone, while visitors still read something else; otherwise `@guest` stops existing (its
  // entries on the Workspace stay part of the permission design)
  const unpublish = async () => {
    if (canvas && !workspaceOpen) {
      const others = apart.filter((e) => isCanvas(e) && !outline.get(e)?.deleted)
      const elsewhere = new Set((await Promise.all(others.map(api.canvas))).flatMap((other) => other.shown))
      const changes = closingCanvas(rules, outline, await api.canvas(canvas.entity_id), elsewhere)
      const left = openedApart(applied(rules, changes), outline).some((e) => outline.get(e)?.deleted === false)
      if (!left) await api.setAnonymous(false)
      await api.setAll(changes)
    } else await api.setAnonymous(false)
  }
  const copy = async () => {
    try { await navigator.clipboard.writeText(link); setCopied('copied') } catch { setCopied('manual') }
  }
  const change = (failedKey: string, work: () => Promise<void>) => {
    if (busy) return
    setBusy(true)
    setFailure(null)
    setCopied(null)
    work().then(copy).catch((error: unknown) => setFailure(t(failedKey, { error: describeError(error) }))).finally(() => setBusy(false))
  }
  const tabs = [
    { key: 'link', label: t('aiworkspace.shell.share.link'), icon: Link2 },
    { key: 'entries', label: t('aiworkspace.shell.share.entries'), icon: Users },
  ]
  const switchTab = (event: ReactKeyboardEvent<HTMLButtonElement>, index: number) => {
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : event.key === 'ArrowRight' ? (index + 1) % tabs.length : event.key === 'ArrowLeft' ? (index + tabs.length - 1) % tabs.length : null
    if (next === null) return
    event.preventDefault()
    setTab(tabs[next].key)
    event.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('[role="tab"]')[next]?.focus()
  }
  return (
    <Modal label={t('aiworkspace.shell.share.label')} testId="aiws-share-panel" className="aiws-share-dialog" onClose={onClose}>
      <FocusTrap open getTabbable={(root) => Array.from(root.querySelectorAll<HTMLElement>('button, input, select, [tabindex]')).filter((element) => element.tabIndex >= 0 && !element.matches(':disabled') && !element.closest('[hidden]'))}>
        <div className="aiws-share-dialog-layout" tabIndex={-1} onKeyDown={(event) => { if (event.key !== 'Escape') event.stopPropagation() }}>
          <div className="aiws-share-dialog-head">
            <div className="aiws-share-heading">
              <h2>{t('aiworkspace.shell.share.button')}</h2>
              <p className="aiws-muted">{t('aiworkspace.shell.share.destination', { where })}</p>
            </div>
            <button type="button" className="aiws-tool" aria-label={t('aiworkspace.common.close')} data-testid="aiws-share-close" onClick={onClose}><X size={20} /></button>
          </div>
          {canManage && shownCanvas && (
            <fieldset className="aiws-share-scope" disabled={busy}>
              <legend>{t('aiworkspace.shell.share.scope')}</legend>
              {[
                { key: 'canvas', checked: !whole, label: t('aiworkspace.shell.share.scopeCanvas'), note: canvasName },
                { key: 'workspace', checked: whole, label: t('aiworkspace.shell.share.scopeWorkspace'), note: t('aiworkspace.shell.share.scopeWorkspaceNote') },
              ].map((option) => (
                <label key={option.key} className="aiws-share-entry-option">
                  <input type="radio" name={`${id}-scope`} checked={option.checked} data-testid={`aiws-share-scope-${option.key}`} onChange={() => { setWhole(option.key === 'workspace'); setCopied(null); setFailure(null) }} />
                  <span>{option.label}<small className="aiws-muted">{option.note}</small></span>
                </label>
              ))}
            </fieldset>
          )}
          {canManage && (
            <div className="aiws-share-tabs" role="tablist" aria-label={t('aiworkspace.shell.share.label')}>
              {tabs.map(({ key, label, icon: Icon }, index) => (
                <button key={key} type="button" role="tab" id={`${id}-${key}-tab`} aria-controls={`${id}-${key}-panel`} aria-selected={tab === key} tabIndex={tab === key ? 0 : -1} data-testid={`aiws-share-tab-${key}`} onClick={() => setTab(key)} onKeyDown={(event) => switchTab(event, index)}>
                  <Icon size={16} aria-hidden="true" />{label}
                </button>
              ))}
            </div>
          )}
          <div className="aiws-share-dialog-body">
            <div id={`${id}-link-panel`} role={canManage ? 'tabpanel' : undefined} aria-labelledby={canManage ? `${id}-link-tab` : undefined} hidden={tab !== 'link'}>
              <div className="aiws-share-link-content">
                <section className="aiws-share-section">
                  <h3>{t('aiworkspace.shell.share.link')}</h3>
                  <div className="aiws-share-link-row">
                    <input readOnly aria-label={t('aiworkspace.shell.share.link')} value={link} data-testid="aiws-share-link" onFocus={(event) => event.target.select()} />
                    <button type="button" className="is-primary" data-testid="aiws-share-copy" onClick={() => { void copy() }}>
                      {copied === 'copied' ? <Check size={16} aria-hidden="true" /> : <Copy size={16} aria-hidden="true" />}{t('aiworkspace.shell.share.copyTitle')}
                    </button>
                  </div>
                  {copied && <div className="aiws-muted" role="status">{copied === 'manual' ? t('aiworkspace.shell.share.copyManually') : t(open ? 'aiworkspace.shell.share.copiedPublic' : 'aiworkspace.shell.share.copied')}</div>}
                </section>
                {grants.data && (
                  <section className={`aiws-share-access${open ? ' is-public' : ''}`} data-testid="aiws-share-public-state" data-public={open ? 'true' : 'false'} data-scope={workspaceOpen ? 'workspace' : open ? 'canvas' : 'none'}>
                    <div className="aiws-share-access-title">
                      {open ? <Globe size={18} aria-hidden="true" /> : <LockKeyhole size={18} aria-hidden="true" />}
                      <h3>{t(open ? 'aiworkspace.shell.share.publicTitle' : 'aiworkspace.shell.share.privateTitle')}</h3>
                    </div>
                    <p className="aiws-muted">{t(!open ? 'aiworkspace.shell.share.privateNote' : canvas && workspaceOpen ? 'aiworkspace.shell.share.publicWhole' : 'aiworkspace.shell.share.publicOn', { where })}</p>
                    {canManage && !workspaceOpen && shownNames && <p className="aiws-muted" data-testid="aiws-share-shown">{t('aiworkspace.shell.share.shown', { names: shownNames })}</p>}
                    {unreadable.length > 0 && <p data-testid="aiws-share-missing">{t('aiworkspace.shell.share.missing', { names: names(unreadable) })}</p>}
                    {canManage && apartNames && <p className="aiws-muted" data-testid="aiws-share-apart">{t(anonymous ? 'aiworkspace.shell.share.apart' : 'aiworkspace.shell.share.apartNext', { names: apartNames })}</p>}
                    {canManage && (
                      <div className="aiws-share-access-actions">
                        {unreadable.length > 0 && <button type="button" data-testid="aiws-share-include" disabled={busy || grants.loading} onClick={() => change('aiworkspace.shell.share.publishFailed', include)}>{t('aiworkspace.shell.share.include')}</button>}
                        {(!open || (canvas && workspaceOpen)) && (
                          <button type="button" data-testid="aiws-share-publish" disabled={busy || grants.loading} title={t('aiworkspace.shell.share.publishHint')} onClick={() => change('aiworkspace.shell.share.publishFailed', publish)}>
                            <Globe size={16} aria-hidden="true" />{t(!canvas ? 'aiworkspace.shell.share.publishWorkspace' : open ? 'aiworkspace.shell.share.onlyCanvas' : 'aiworkspace.shell.share.publishCanvas')}
                          </button>
                        )}
                        {(open || (!canvas && apart.length > 0)) && <button type="button" data-testid="aiws-share-unpublish" disabled={busy || grants.loading} onClick={() => change('aiworkspace.shell.share.unpublishFailed', unpublish)}>{t('aiworkspace.shell.share.unpublish')}</button>}
                      </div>
                    )}
                  </section>
                )}
                {!shell.identity.guest && !shell.identity.restricted && (
                  <section className="aiws-share-section" data-testid="aiws-share-homestation">
                    <button type="button" data-testid="aiws-share-homestation-publish" disabled={!store.session.info().public_base} title={store.session.info().public_base ? undefined : t('aiworkspace.home.noPage')}
                      onClick={() => { if (publishToHomeStation(store.session.info(), canvas, shell.home === null)) onClose() }}>
                      <Home size={16} aria-hidden="true" />{t('aiworkspace.shell.homestation.publish')}
                    </button>
                    <p className="aiws-muted">{t('aiworkspace.shell.homestation.note', { where })}</p>
                  </section>
                )}
                {grants.loading && !grants.data && <div className="aiws-muted" role="status">{t('aiworkspace.shell.share.loading')}</div>}
                {grants.error && <div className="aiws-error" role="alert">{grants.error}</div>}
                {failure && <div className="aiws-error" role="alert" data-testid="aiws-share-error">{failure}</div>}
                {canManage && <button type="button" className="aiws-share-collab" data-testid="aiws-share-collab" onClick={() => { onClose(); shell.openPermissions() }}><Users size={16} aria-hidden="true" />{t('aiworkspace.shell.share.grantInCollab')}</button>}
              </div>
            </div>
            {canManage && <div id={`${id}-entries-panel`} role="tabpanel" aria-labelledby={`${id}-entries-tab`} hidden={tab !== 'entries'}><ShareEntries client={shell.client} workspaceId={store.session.workspaceId} canvas={canvas} shown={names(shown)} /></div>}
          </div>
          {!shell.identity.guest && <div className="aiws-share-dialog-foot aiws-muted">{t('aiworkspace.shell.share.exportHint')}</div>}
        </div>
      </FocusTrap>
    </Modal>
  )
}
