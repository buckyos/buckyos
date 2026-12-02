/**
 * "Add mount": makes a folder of the Zone that is a link to a network share
 * (`smb://`) or to a folder of the device the Zone runs on (`file://`).
 *
 * The wizard's work is finding the address: it scans the local network for
 * file servers, lists a server's shares and the folders inside, and browses
 * the device's folders. An address can always be typed or pasted instead.
 */

import clsx from 'clsx'
import { ChevronRight, CornerLeftUp, FolderClosed, HardDrive, Network, RefreshCw, Server, X } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import {
  mountErrorReason,
  mountNameOf,
  mountSchemeOf,
  mountSource,
  smbAddressOf,
  type MountBrowseResult,
  type MountCredentials,
  type MountDiscovery,
  type MountInfo,
  type MountScheme,
  type MountSchemes,
} from '../data/mounts'
import { entryNameSchemaFor, validationFallback } from '../data/schemas'
import { toUiError, type UiError } from '../data/state'
import { copyPathText } from '../data/urls'

export interface MountWizardRequest {
  /** DFS path of the folder the mount is added to. */
  parentPath: string
}

interface Props {
  request: MountWizardRequest | null
  mobile?: boolean
  /** Asks for the BuckyOS sudo password; resolves the token, or null when cancelled. */
  requestSudo: () => Promise<string | null>
  onClose: () => void
  onAdded: (mount: MountInfo) => void
}

const DEVICE_ROOT = 'file:///'

function Spinner() {
  return <RefreshCw size={14} className="shrink-0 animate-spin text-[color:var(--cp-muted)]" aria-hidden />
}

export function MountWizard({ request, mobile, requestSudo, onClose, onAdded }: Props) {
  if (!request) return null
  return <Wizard key={request.parentPath} request={request} mobile={mobile} requestSudo={requestSudo} onClose={onClose} onAdded={onAdded} />
}

function Wizard({ request, mobile, requestSudo, onClose, onAdded }: Props & { request: MountWizardRequest }) {
  const { t } = useI18n()
  const source = mountSource()
  const [schemes, setSchemes] = useState<MountSchemes | null>(null)
  const [scheme, setScheme] = useState<MountScheme>('smb')
  const [address, setAddress] = useState('')
  const [listing, setListing] = useState<MountBrowseResult | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<UiError | null>(null)
  const [discovery, setDiscovery] = useState<MountDiscovery | null>(null)
  const [scanning, setScanning] = useState(false)
  const [needAccount, setNeedAccount] = useState(false)
  const [credentials, setCredentials] = useState<MountCredentials>({})
  const [name, setName] = useState('')
  const [nameError, setNameError] = useState<string | null>(null)
  const [submitting, setSubmitting] = useState(false)
  const nameTouched = useRef(false)
  const sudoToken = useRef<string | null>(null)
  const run = useRef(0)
  const text = useCallback((err: UiError) => t(err.messageKey, err.fallback), [t])

  const scan = useCallback(() => {
    if (!source) return
    setScanning(true)
    source.discover().then(setDiscovery).catch(() => setDiscovery({ hosts: [], networks: [], scanned: 0 })).finally(() => setScanning(false))
  }, [source])

  useEffect(() => {
    if (!source) return
    let alive = true
    source.list().then((result) => {
      if (!alive) return
      setSchemes(result.schemes)
      if (result.schemes.smb.available) scan()
      else if (result.schemes.file.available) setScheme('file')
    }).catch((err: unknown) => { if (alive) setError(toUiError(err)) })
    return () => { alive = false }
  }, [source, scan])

  const suggestName = (target: string) => {
    if (!nameTouched.current) setName(mountNameOf(target))
  }

  /** The device's folders are shown to the owner after the sudo password. */
  const sudo = async (): Promise<boolean> => {
    if (sudoToken.current) return true
    const token = await requestSudo()
    if (!token) return false
    sudoToken.current = token
    return true
  }

  /** Lists what is under an address; a refused account opens the account fields, a missing sudo asks for it once. */
  const open = async (target: string, account: MountCredentials = credentials, retried = false): Promise<void> => {
    if (!source) return
    const token = ++run.current
    setAddress(target)
    setLoading(true)
    setError(null)
    try {
      const result = await source.browse(target, { credentials: account, sudoToken: sudoToken.current ?? undefined })
      if (run.current !== token) return
      setListing(result)
      setAddress(result.target)
      setNeedAccount(false)
      if (result.mountable) suggestName(result.target)
    } catch (err) {
      if (run.current !== token) return
      const ui = toUiError(err)
      const reason = mountErrorReason(ui)
      if (ui.code === 'SUDO_REQUIRED' && !retried) {
        sudoToken.current = null
        if (await sudo()) return open(target, account, true)
        setError(null)
        return
      }
      setListing(null)
      if (reason === 'smb_auth') {
        setNeedAccount(true)
        setError(account.username ? ui : null)
      } else if (reason === 'smb_share' && !account.username?.trim() && mountSchemeOf(target) === 'smb') {
        // Some systems report a share that needs an account as missing when asked as a guest.
        setNeedAccount(true)
        setError(ui)
      } else if (reason === 'smb_unavailable' && mountSchemeOf(target) === 'smb' && schemes?.smb.available) {
        // This device cannot list a server's shares: the share name is typed after the server.
        setError({ ...ui, messageKey: 'filebrowser.mount.typeShare', fallback: 'This device cannot list the shares of a server. Add the share name to the address: smb://server/share' })
      } else setError(ui)
    } finally {
      if (run.current === token) setLoading(false)
    }
  }

  const pickScheme = async (next: MountScheme) => {
    if (next === scheme) return
    run.current += 1
    setScheme(next)
    setListing(null)
    setError(null)
    setNeedAccount(false)
    setLoading(false)
    setAddress('')
    if (next === 'file') {
      if (schemes?.file.sudo && !await sudo()) { setScheme('smb'); return }
      void open(DEVICE_ROOT)
    }
  }

  const go = () => {
    const typed = address.trim()
    if (!typed) return
    void open(scheme === 'smb' ? smbAddressOf(typed) : typed)
  }

  const target = listing?.mountable && listing.target === address.trim() ? listing.target : address.trim() && (scheme === 'smb' ? smbAddressOf(address) : address.trim())
  const canSubmit = !!target && !!name.trim() && !submitting && !loading && (listing ? listing.mountable || listing.target !== address.trim() : true)

  const submit = async (retried = false): Promise<void> => {
    if (!source || !target) return
    const parsed = entryNameSchemaFor(request.parentPath).safeParse(name.trim())
    if (!parsed.success) {
      const key = parsed.error.issues[0]?.message ?? ''
      setNameError(t(key, validationFallback[key] ?? key))
      return
    }
    setSubmitting(true)
    setError(null)
    setNameError(null)
    try {
      const mount = await source.add(request.parentPath, parsed.data, target, { credentials, sudoToken: sudoToken.current ?? undefined })
      onAdded(mount)
      onClose()
    } catch (err) {
      const ui = toUiError(err)
      const reason = mountErrorReason(ui)
      if (ui.code === 'SUDO_REQUIRED' && !retried) {
        sudoToken.current = null
        setSubmitting(false)
        if (await sudo()) return submit(true)
        return
      }
      if (reason === 'mount_name') setNameError(text(ui))
      else {
        if (reason === 'smb_auth') setNeedAccount(true)
        setError(ui)
      }
    } finally {
      setSubmitting(false)
    }
  }

  const available = schemes ? (scheme === 'smb' ? schemes.smb.available : schemes.file.available) : true
  const showServers = scheme === 'smb' && !listing && !loading && !needAccount
  const crumbs = listing ? crumbsOf(listing.target) : []
  const tab = (value: MountScheme, label: string, icon: React.ReactNode, enabled: boolean, why?: string) => (
    <button
      type="button"
      role="tab"
      aria-selected={scheme === value}
      disabled={!enabled}
      title={enabled ? undefined : why}
      data-testid={`mount-tab-${value}`}
      onClick={() => void pickScheme(value)}
      className={clsx('flex h-9 min-w-0 flex-1 items-center justify-center gap-2 rounded-[8px] px-3 text-[13px] disabled:opacity-45', scheme === value ? 'bg-[color:var(--cp-surface-opaque)] font-medium text-[color:var(--cp-text)] shadow-[0_0_0_1px_var(--files-hairline)]' : 'text-[color:var(--cp-muted)]')}
    >
      {icon}
      <span className="truncate">{label}</span>
    </button>
  )

  return (
    <div className="absolute inset-0 z-50 flex items-center justify-center">
      <div className="files-scrim absolute inset-0" onClick={() => { if (!submitting) onClose() }} />
      <form
        role="dialog"
        aria-modal="true"
        aria-label={t('filebrowser.mount.title', 'Add mount')}
        data-testid="mount-wizard"
        onKeyDown={(event) => { if (event.key === 'Escape' && !submitting) { event.stopPropagation(); onClose() } }}
        onSubmit={(event) => { event.preventDefault(); if (canSubmit) void submit() }}
        className={clsx(
          'relative flex flex-col border border-[color:var(--files-hairline)] bg-[color:var(--cp-surface-opaque)] shadow-[var(--cp-panel-shadow)]',
          mobile ? 'h-full w-full' : 'max-h-[min(92%,640px)] w-[min(94%,560px)] rounded-[12px]',
        )}
      >
        <div className="flex shrink-0 items-start gap-3 px-5 pb-3 pt-4">
          <div className="min-w-0 flex-1">
            <div className="text-[16px] font-medium text-[color:var(--cp-text)]">{t('filebrowser.mount.title', 'Add mount')}</div>
            <p className="mt-1 text-[13px] leading-5 text-[color:var(--cp-muted)]">
              {t('filebrowser.mount.intro', 'A folder that shows files stored somewhere else. The files stay where they are.')}
            </p>
          </div>
          <button type="button" className="files-icon-btn -mr-2 -mt-1" aria-label={t('common.close', 'Close')} onClick={onClose} disabled={submitting}><X size={16} /></button>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto px-5">
          <div role="tablist" className="flex gap-1 rounded-[10px] bg-[color:var(--cp-surface-2-opaque)] p-1">
            {tab('smb', t('filebrowser.mount.network', 'Network share'), <Network size={16} className="shrink-0" />, schemes?.smb.available ?? true, schemes?.smb.detail)}
            {tab('file', t('filebrowser.mount.device', 'Folder on this device'), <HardDrive size={16} className="shrink-0" />, schemes?.file.available ?? false, t('filebrowser.mount.error.mount_owner_only', 'Only the Zone owner can mount a folder of this device'))}
          </div>

          {!available ? (
            <p className="mt-4 text-[13px] leading-5 text-[color:var(--cp-muted)]" data-testid="mount-unavailable">
              {scheme === 'smb' ? (schemes?.smb.detail ?? t('filebrowser.mount.error.smb_unavailable', 'This device cannot connect to network shares')) : t('filebrowser.mount.error.mount_owner_only', 'Only the Zone owner can mount a folder of this device')}
            </p>
          ) : (
            <>
              <label className="mt-4 block">
                <span className="files-label mb-1.5 block">{t('filebrowser.mount.address', 'Address')}</span>
                <span className="flex gap-2">
                  <input
                    type="text"
                    spellCheck={false}
                    autoCapitalize="off"
                    autoCorrect="off"
                    value={address}
                    data-testid="mount-address"
                    placeholder={scheme === 'smb' ? 'smb://192.168.1.20/photo' : 'file:///mnt/disk1/photos'}
                    onChange={(event) => { setAddress(event.target.value); setError(null) }}
                    onKeyDown={(event) => { if (event.key === 'Enter') { event.preventDefault(); go() } }}
                    className="files-input min-w-0 flex-1 font-[family-name:var(--files-mono)] text-[13px]"
                  />
                  <button type="button" className="files-btn shrink-0" onClick={go} disabled={!address.trim() || loading} data-testid="mount-go">{t('filebrowser.mount.go', 'Browse')}</button>
                </span>
              </label>

              <div className="mt-3 overflow-hidden rounded-[10px] border border-[color:var(--files-hairline)]" data-testid="mount-browser">
                <div className="flex h-9 items-center gap-1 border-b border-[color:var(--files-hairline)] bg-[color:var(--cp-surface-2-opaque)] px-2 text-[13px]">
                  {listing ? (
                    <>
                      <button
                        type="button"
                        className="files-icon-btn !h-7 !min-w-7 !p-0"
                        aria-label={t('filebrowser.mount.up', 'Up')}
                        data-testid="mount-up"
                        onClick={() => { if (listing.parent) void open(listing.parent); else { run.current += 1; setListing(null); setAddress('') } }}
                        disabled={!listing.parent && scheme === 'file'}
                      >
                        <CornerLeftUp size={14} />
                      </button>
                      <span className="flex min-w-0 flex-1 items-center gap-1 overflow-hidden text-[color:var(--cp-muted)]">
                        {crumbs.map((crumb, index) => (
                          <span key={index} className="flex min-w-0 items-center gap-1">
                            {index > 0 ? <ChevronRight size={12} className="shrink-0 opacity-60" /> : null}
                            <span className={clsx('truncate', index === crumbs.length - 1 && 'font-medium text-[color:var(--cp-text)]')}>{crumb}</span>
                          </span>
                        ))}
                      </span>
                    </>
                  ) : needAccount ? (
                    <>
                      <button
                        type="button"
                        className="files-icon-btn !h-7 !min-w-7 !p-0"
                        aria-label={t('filebrowser.mount.up', 'Up')}
                        data-testid="mount-up"
                        onClick={() => { run.current += 1; setNeedAccount(false); setError(null); setAddress('') }}
                      >
                        <CornerLeftUp size={14} />
                      </button>
                      <span className="min-w-0 flex-1 truncate font-medium text-[color:var(--cp-text)]">{serverOf(address)}</span>
                    </>
                  ) : scheme === 'smb' ? (
                    <>
                      <span className="min-w-0 flex-1 truncate px-1 text-[color:var(--cp-muted)]">
                        {scanning
                          ? t('filebrowser.mount.scanning', 'Looking for file servers on your network…')
                          : t('filebrowser.mount.found', 'File servers on your network')}
                      </span>
                      {scanning ? <Spinner /> : (
                        <button type="button" className="files-btn files-btn-ghost !h-7 gap-1.5 !px-2 text-[12px]" onClick={scan} data-testid="mount-scan">
                          <RefreshCw size={13} />
                          {t('filebrowser.mount.rescan', 'Scan again')}
                        </button>
                      )}
                    </>
                  ) : (
                    <span className="px-1 text-[color:var(--cp-muted)]">{t('filebrowser.mount.deviceFolders', 'Folders of this device')}</span>
                  )}
                </div>
                <div className={clsx('overflow-y-auto', mobile ? 'max-h-[40vh] min-h-[160px]' : 'h-[208px]')}>
                  {loading ? (
                    <div className="flex h-full items-center justify-center gap-2 text-[13px] text-[color:var(--cp-muted)]" data-testid="mount-loading"><Spinner />{t('filebrowser.mount.connecting', 'Connecting…')}</div>
                  ) : needAccount ? (
                    <AccountForm
                      credentials={credentials}
                      onChange={setCredentials}
                      onSubmit={() => void open(address.trim() ? (scheme === 'smb' ? smbAddressOf(address) : address) : '', credentials)}
                      server={serverOf(address)}
                    />
                  ) : listing ? (
                    listing.entries.length ? (
                      <ul>
                        {listing.entries.map((entry) => (
                          <li key={entry.url}>
                            <button type="button" className="fb-row flex h-9 w-full items-center gap-2 px-3 text-left text-[14px]" data-testid={`mount-entry-${entry.name}`} onClick={() => void open(entry.url)}>
                              {entry.kind === 'share' ? <HardDrive size={16} className="shrink-0 text-[color:var(--cp-muted)]" /> : <FolderClosed size={16} className="shrink-0 text-[color:var(--cp-muted)]" />}
                              <span className="min-w-0 flex-1 truncate">{entry.name}</span>
                              {entry.comment ? <span className="max-w-[45%] shrink-0 truncate text-[12px] text-[color:var(--cp-muted)]">{entry.comment}</span> : null}
                              <ChevronRight size={14} className="shrink-0 text-[color:var(--cp-muted)]" />
                            </button>
                          </li>
                        ))}
                        {listing.truncated ? <li className="px-3 py-2 text-[12px] text-[color:var(--cp-muted)]">{t('filebrowser.mount.truncated', 'More folders are not shown. Type the path in the address.')}</li> : null}
                      </ul>
                    ) : (
                      <p className="px-3 py-3 text-[13px] text-[color:var(--cp-muted)]">
                        {listing.mountable ? t('filebrowser.mount.noFolders', 'No folders inside. This one can be mounted.') : t('filebrowser.mount.noShares', 'This server shows no shares to this account.')}
                      </p>
                    )
                  ) : showServers ? (
                    discovery?.hosts.length ? (
                      <ul>
                        {discovery.hosts.map((host) => (
                          <li key={host.address}>
                            <button type="button" className="fb-row flex h-9 w-full items-center gap-2 px-3 text-left text-[14px]" data-testid={`mount-host-${host.address}`} onClick={() => void open(host.url)}>
                              <Server size={16} className="shrink-0 text-[color:var(--cp-muted)]" />
                              <span className="min-w-0 flex-1 truncate">{host.name ?? host.address}</span>
                              {host.name ? <span className="shrink-0 font-[family-name:var(--files-mono)] text-[12px] tabular-nums text-[color:var(--cp-muted)]">{host.address}</span> : null}
                              <ChevronRight size={14} className="shrink-0 text-[color:var(--cp-muted)]" />
                            </button>
                          </li>
                        ))}
                      </ul>
                    ) : scanning ? null : (
                      <p className="px-3 py-3 text-[13px] leading-5 text-[color:var(--cp-muted)]" data-testid="mount-no-servers">
                        {discovery?.networks.length
                          ? t('filebrowser.mount.noServers', 'No file server answered on {{networks}}. Type the server\'s name or address above.', { networks: discovery.networks.join(', ') })
                          : t('filebrowser.mount.noNetwork', 'Type the server\'s name or address above.')}
                      </p>
                    )
                  ) : null}
                </div>
              </div>

              {error ? <p className="mt-2 text-[13px] leading-5 text-[color:var(--cp-danger)]" role="alert" data-testid="mount-error">{text(error)}</p> : null}

              <label className="mt-4 block">
                <span className="files-label mb-1.5 block">{t('filebrowser.mount.name', 'Folder name')}</span>
                <input
                  type="text"
                  value={name}
                  data-testid="mount-name"
                  onChange={(event) => { nameTouched.current = true; setName(event.target.value); setNameError(null) }}
                  className="files-input"
                />
              </label>
              {nameError ? <p className="mt-1.5 text-[12px] text-[color:var(--cp-danger)]" role="alert" data-testid="mount-name-error">{nameError}</p> : null}
              <p className="mt-2 break-all pb-1 text-[12px] leading-5 text-[color:var(--cp-muted)]" data-testid="mount-summary">
                <span className="font-[family-name:var(--files-mono)]">{copyPathText(`${request.parentPath === '/' ? '' : request.parentPath}/${name.trim() || '…'}`)}</span>
                {' → '}
                <span className="font-[family-name:var(--files-mono)]">{target || '…'}</span>
              </p>
            </>
          )}
        </div>

        <div className="flex shrink-0 justify-end gap-2 px-5 pb-4 pt-3">
          <button type="button" className="files-btn" onClick={onClose} disabled={submitting}>{t('common.cancel', 'Cancel')}</button>
          <button type="submit" className="files-btn files-btn-primary" disabled={!canSubmit || !available} data-testid="mount-submit">
            {submitting ? t('filebrowser.mount.adding', 'Connecting…') : t('filebrowser.mount.add', 'Add mount')}
          </button>
        </div>
      </form>
    </div>
  )
}

/** `smb://nas/photo/2024` → ['nas', 'photo', '2024']; `file:///mnt/disk1` → ['/', 'mnt', 'disk1']. */
function crumbsOf(target: string): string[] {
  const decode = (segment: string) => { try { return decodeURIComponent(segment) } catch { return segment } }
  if (/^file:/i.test(target)) return ['/', ...target.replace(/^file:\/\/\/?/i, '').split('/').filter(Boolean).map(decode)]
  return target.replace(/^smb:\/\//i, '').split('/').filter(Boolean).map(decode)
}

function serverOf(address: string): string {
  return address.trim().replace(/^smb:\/\//i, '').replace(/^[\\/]+/, '').split(/[\\/]/)[0]?.split('@').pop() ?? ''
}

function AccountForm({ credentials, onChange, onSubmit, server }: { credentials: MountCredentials; onChange: (next: MountCredentials) => void; onSubmit: () => void; server: string }) {
  const { t } = useI18n()
  const enter = (event: React.KeyboardEvent) => { if (event.key === 'Enter') { event.preventDefault(); onSubmit() } }
  return (
    <div className="flex flex-col gap-3 px-3 py-3" data-testid="mount-account">
      <p className="text-[13px] leading-5 text-[color:var(--cp-muted)]">{t('filebrowser.mount.account', 'Sign in to {{server}} with an account of that server.', { server: server || t('filebrowser.mount.theServer', 'the server') })}</p>
      <input
        type="text"
        autoFocus
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        autoComplete="off"
        aria-label={t('filebrowser.mount.username', 'User name')}
        placeholder={t('filebrowser.mount.username', 'User name')}
        value={credentials.username ?? ''}
        data-testid="mount-username"
        onChange={(event) => onChange({ ...credentials, username: event.target.value })}
        onKeyDown={enter}
        className="files-input"
      />
      <input
        type="password"
        autoComplete="new-password"
        aria-label={t('filebrowser.mount.password', 'Password')}
        placeholder={t('filebrowser.mount.password', 'Password')}
        value={credentials.password ?? ''}
        data-testid="mount-password"
        onChange={(event) => onChange({ ...credentials, password: event.target.value })}
        onKeyDown={enter}
        className="files-input"
      />
      <div className="flex justify-end">
        <button type="button" className="files-btn" onClick={onSubmit} disabled={!credentials.username?.trim()} data-testid="mount-connect">{t('filebrowser.mount.connect', 'Connect')}</button>
      </div>
    </div>
  )
}

export interface MountReconnectRequest {
  id: string
  name: string
  target: string
  username?: string
  error?: string
}

/** A mount whose share is not connected: try again, with another account when the old one is refused. */
export function MountReconnectDialog({ request, onClose, onDone }: { request: MountReconnectRequest | null; onClose: () => void; onDone: (mount: MountInfo) => void }) {
  if (!request) return null
  return <Reconnect key={request.id} request={request} onClose={onClose} onDone={onDone} />
}

function Reconnect({ request, onClose, onDone }: { request: MountReconnectRequest; onClose: () => void; onDone: (mount: MountInfo) => void }) {
  const { t } = useI18n()
  const [credentials, setCredentials] = useState<MountCredentials>({ username: request.username ?? '' })
  const [changeAccount, setChangeAccount] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(request.error ?? null)
  const submit = async () => {
    const source = mountSource()
    if (!source) return
    setBusy(true)
    setError(null)
    try {
      onDone(await source.reconnect(request.id, changeAccount ? credentials : undefined))
      onClose()
    } catch (err) {
      const ui = toUiError(err)
      if (mountErrorReason(ui) === 'smb_auth') setChangeAccount(true)
      setError(t(ui.messageKey, ui.fallback))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="absolute inset-0 z-50 flex items-center justify-center">
      <div className="files-scrim absolute inset-0" onClick={() => { if (!busy) onClose() }} />
      <form
        role="dialog"
        aria-modal="true"
        aria-label={t('filebrowser.mount.reconnectTitle', 'Reconnect {{name}}', { name: request.name })}
        data-testid="mount-reconnect"
        onKeyDown={(event) => { if (event.key === 'Escape' && !busy) { event.stopPropagation(); onClose() } }}
        onSubmit={(event) => { event.preventDefault(); void submit() }}
        className="relative w-[min(92%,400px)] rounded-[12px] border border-[color:var(--files-hairline)] bg-[color:var(--cp-surface-opaque)] p-5 shadow-[var(--cp-panel-shadow)]"
      >
        <div className="text-[16px] font-medium text-[color:var(--cp-text)]">{t('filebrowser.mount.reconnectTitle', 'Reconnect {{name}}', { name: request.name })}</div>
        <p className="mt-2 break-all font-[family-name:var(--files-mono)] text-[12px] text-[color:var(--cp-muted)]">{request.target}</p>
        {error ? <p className="mt-3 text-[13px] leading-5 text-[color:var(--cp-danger)]" role="alert" data-testid="mount-reconnect-error">{error}</p> : null}
        {changeAccount ? (
          <div className="mt-3 flex flex-col gap-2">
            <input type="text" autoCapitalize="off" autoCorrect="off" spellCheck={false} autoComplete="off" className="files-input" aria-label={t('filebrowser.mount.username', 'User name')} placeholder={t('filebrowser.mount.username', 'User name')} value={credentials.username ?? ''} data-testid="mount-username" onChange={(event) => setCredentials({ ...credentials, username: event.target.value })} />
            <input type="password" autoComplete="new-password" className="files-input" aria-label={t('filebrowser.mount.password', 'Password')} placeholder={t('filebrowser.mount.password', 'Password')} value={credentials.password ?? ''} data-testid="mount-password" onChange={(event) => setCredentials({ ...credentials, password: event.target.value })} />
          </div>
        ) : request.target.startsWith('smb://') ? (
          <button type="button" className="mt-3 text-[13px] text-[color:var(--cp-accent)] underline-offset-2 hover:underline" onClick={() => setChangeAccount(true)} data-testid="mount-change-account">{t('filebrowser.mount.changeAccount', 'Use another account')}</button>
        ) : null}
        <div className="mt-5 flex justify-end gap-2">
          <button type="button" className="files-btn" onClick={onClose} disabled={busy}>{t('common.cancel', 'Cancel')}</button>
          <button type="submit" className="files-btn files-btn-primary" disabled={busy} data-testid="mount-reconnect-submit">{busy ? t('filebrowser.mount.adding', 'Connecting…') : t('filebrowser.mount.reconnect', 'Reconnect')}</button>
        </div>
      </form>
    </div>
  )
}
