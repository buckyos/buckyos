import { Alert, Button, Dialog, DialogActions, DialogContent, DialogTitle, IconButton, TextField, Tooltip, useMediaQuery } from '@mui/material'
import { Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'
import type { PublisherKey, PublisherTrust } from '../../../../api/config_feed'
import { useI18n } from '../../../../i18n/provider'
import { ANY_DOMAIN, DID_PATTERN, KNOWN_DOMAINS, SENSITIVE_DOMAINS, parseJwk, parsePublisherEntry, parseTrust, trustEntries, validDomain } from './model'

interface TrustRow { domain: string; value: string }

const KNOWN_DOMAINS_LIST = 'config-feed-known-domains'

/**
 * Adds a publisher or edits one: its trust per domain and its signing keys. The DID of an
 * existing entry is fixed. A new row has no domain until one is chosen; `*` warns which
 * sensitive domains it also covers. Pasting the entry `config-feed keygen` prints into the
 * key field fills the whole form.
 */
export function PublisherDialog({ open, editing, takenDids, maxTrust, onClose, onSave }: {
  open: boolean
  editing: PublisherTrust | null
  takenDids: readonly string[]
  maxTrust: number
  onClose: () => void
  onSave: (entry: PublisherTrust) => Promise<string | null>
}) {
  const { t } = useI18n()
  const fullScreen = useMediaQuery('(max-width: 599px)')
  const [did, setDid] = useState(editing?.did ?? '')
  const [rows, setRows] = useState<TrustRow[]>(() => {
    const entries = editing ? trustEntries(editing.trust) : []
    return entries.length ? entries.map(([domain, value]) => ({ domain, value: String(value) })) : [{ domain: '', value: '50' }]
  })
  const [keys, setKeys] = useState<PublisherKey[]>(editing?.keys ?? [])
  const [kid, setKid] = useState('')
  const [jwkText, setJwkText] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const didText = did.trim()
  const didError = editing ? null
    : didText && !DID_PATTERN.test(didText) ? t('settings.configFeed.didInvalid', 'Enter a DID such as did:web:example.com.')
      : takenDids.includes(didText) ? t('settings.configFeed.didTaken', 'This publisher is already in the list.') : null
  const domains = rows.map((row) => row.domain.trim())
  const rowErrors = rows.map((row, index) => ({
    domain: !domains[index] ? null
      : !validDomain(domains[index]) ? t('settings.configFeed.domainInvalid', 'Use * or lowercase letters, digits, _ and -.')
      : domains.indexOf(domains[index]) !== index ? t('settings.configFeed.domainDuplicate', 'Each domain only once.') : null,
    value: parseTrust(row.value, maxTrust) === null ? t('settings.configFeed.trustInvalid', 'A whole number up to {{max}}.', { max: maxTrust }) : null,
  }))
  const kidText = kid.trim()
  const pendingKey = kidText !== '' || jwkText.trim() !== ''
  const jwk = jwkText.trim() ? parseJwk(jwkText) : null
  const kidError = pendingKey && (!kidText || keys.some((key) => key.kid === kidText))
    ? t('settings.configFeed.kidInvalid', 'Enter a key ID that is not used yet.') : null
  const jwkError = pendingKey && !jwk ? t('settings.configFeed.jwkInvalid', 'Paste an Ed25519 public key in JWK form (kty OKP, crv Ed25519, x).') : null
  const invalid = !didText || !!didError || domains.some((domain) => !domain) || rowErrors.some((row) => row.domain || row.value) || !!kidError || !!jwkError
  const anyRow = rows.find((row) => row.domain.trim() === ANY_DOMAIN)
  const anyTrust = anyRow ? parseTrust(anyRow.value, maxTrust) : null
  const coveredByAny = anyRow && (anyTrust === null || anyTrust >= 0) ? SENSITIVE_DOMAINS.filter((domain) => !domains.includes(domain)) : []

  const pasteKey = (text: string) => {
    const entry = parsePublisherEntry(text)
    if (!entry) {
      setJwkText(text)
      return
    }
    if (!editing) setDid(entry.did)
    if (!editing || entry.did === editing.did) {
      setKeys((current) => [...current, ...entry.keys.filter((key) => !current.some((item) => item.kid === key.kid))])
      const trust = trustEntries(entry.trust)
      if (trust.length && !editing) setRows(trust.map(([domain, value]) => ({ domain, value: String(value) })))
      setKid('')
      setJwkText('')
    }
  }

  const addDomain = (domain: string) => setRows((current) => {
    const empty = current.findIndex((row) => !row.domain.trim())
    return empty >= 0
      ? current.map((row, index) => (index === empty ? { ...row, domain } : row))
      : [...current, { domain, value: '50' }]
  })

  const addKey = () => {
    if (!jwk || kidError || !kidText) return
    setKeys((current) => [...current, { kid: kidText, jwk }])
    setKid('')
    setJwkText('')
  }

  const save = async () => {
    if (invalid) return
    const entry: PublisherTrust = {
      did: editing?.did ?? didText,
      keys: pendingKey && jwk ? [...keys, { kid: kidText, jwk }] : keys,
      trust: Object.fromEntries(rows.map((row) => [row.domain.trim(), parseTrust(row.value, maxTrust) as number])),
    }
    setBusy(true)
    setError(null)
    const failure = await onSave(entry)
    setBusy(false)
    setError(failure)
  }

  return (
    <Dialog open={open} onClose={busy ? undefined : onClose} fullWidth maxWidth="sm" fullScreen={fullScreen} data-testid="config-feed-publisher-dialog">
      <DialogTitle>{editing ? t('settings.configFeed.editPublisher', 'Edit publisher') : t('settings.configFeed.addPublisher', 'Add publisher')}</DialogTitle>
      <DialogContent className="space-y-5">
        <TextField
          fullWidth
          size="small"
          margin="dense"
          label={t('settings.configFeed.did', 'Publisher DID')}
          placeholder="did:web:example.com"
          value={editing?.did ?? did}
          disabled={!!editing || busy}
          error={!!didError}
          helperText={didError ?? undefined}
          onChange={(event) => setDid(event.target.value)}
          slotProps={{ htmlInput: { dir: 'ltr', spellCheck: false, 'data-testid': 'config-feed-publisher-did' } }}
        />

        <fieldset>
          <legend className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('settings.configFeed.trust', 'Trust')}</legend>
          <p className="mt-1 text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>
            {t('settings.configFeed.trustHint', 'Up to {{max}}; below 0 means not allowed. A domain is a namespace such as aicc; * covers every domain.', { max: maxTrust })}
          </p>
          <div className="mt-2 space-y-2">
            {rows.map((row, index) => (
              <div key={index} className="flex items-start gap-2">
                <TextField
                  size="small"
                  sx={{ flex: 1, minWidth: 0 }}
                  label={t('settings.configFeed.domain', 'Domain')}
                  value={row.domain}
                  disabled={busy}
                  error={!!rowErrors[index].domain}
                  helperText={rowErrors[index].domain ?? (domains[index] ? undefined : t('settings.configFeed.domainRequired', 'Type a domain or add one from Known domains.'))}
                  onChange={(event) => setRows((current) => current.map((item, i) => (i === index ? { ...item, domain: event.target.value } : item)))}
                  slotProps={{ htmlInput: { dir: 'ltr', spellCheck: false, list: KNOWN_DOMAINS_LIST, 'data-testid': `config-feed-trust-domain-${index}` } }}
                />
                <TextField
                  size="small"
                  sx={{ width: 96, flexShrink: 0 }}
                  label={t('settings.configFeed.trust', 'Trust')}
                  value={row.value}
                  disabled={busy}
                  error={!!rowErrors[index].value}
                  helperText={rowErrors[index].value ?? undefined}
                  onChange={(event) => setRows((current) => current.map((item, i) => (i === index ? { ...item, value: event.target.value } : item)))}
                  slotProps={{ htmlInput: { inputMode: 'numeric', dir: 'ltr', 'data-testid': `config-feed-trust-value-${index}` } }}
                />
                <Tooltip title={t('settings.configFeed.removeDomain', 'Remove {{domain}}', { domain: row.domain || '—' })}>
                  <span>
                    <IconButton
                      size="small"
                      className="mt-1"
                      disabled={busy || rows.length === 1}
                      aria-label={t('settings.configFeed.removeDomain', 'Remove {{domain}}', { domain: row.domain || '—' })}
                      onClick={() => setRows((current) => current.filter((_, i) => i !== index))}
                    >
                      <Trash2 size={16} />
                    </IconButton>
                  </span>
                </Tooltip>
              </div>
            ))}
          </div>
          {coveredByAny.length > 0 && (
            <Alert severity="warning" className="mt-2" data-testid="config-feed-any-warning">
              {t('settings.configFeed.anyWarning', 'With *, this publisher is also trusted for:')}
              <ul className="mt-1 list-disc space-y-0.5 ps-4">
                {coveredByAny.map((domain) => (
                  <li key={domain}><code dir="ltr">{domain}</code>{' · '}{t(`settings.configFeed.anyWarning.${domain}`, domain)}</li>
                ))}
              </ul>
              {t('settings.configFeed.anyWarningHint', 'If it only needs some domains, list those instead, such as aicc.')}
            </Alert>
          )}
          <Button size="small" variant="text" className="mt-1" startIcon={<Plus size={14} />} disabled={busy} onClick={() => setRows((current) => [...current, { domain: '', value: '50' }])}>
            {t('settings.configFeed.addDomain', 'Add domain')}
          </Button>
          <datalist id={KNOWN_DOMAINS_LIST}>
            {KNOWN_DOMAINS.map((domain) => <option key={domain} value={domain} />)}
          </datalist>
          <div className="mt-2" data-testid="config-feed-known-domains">
            <p className="text-xs font-medium" style={{ color: 'var(--cp-text)' }}>{t('settings.configFeed.knownDomains', 'Known domains')}</p>
            <ul className="mt-1 space-y-1">
              {KNOWN_DOMAINS.map((domain) => (
                <li key={domain} data-domain={domain} className="flex items-start gap-2 text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>
                  <span className="min-w-0 flex-1">
                    <code dir="ltr" style={{ color: 'var(--cp-text)' }}>{domain}</code>
                    {' · '}
                    {t(`settings.configFeed.knownDomain.${domain === ANY_DOMAIN ? 'any' : domain}`, domain)}
                  </span>
                  {!domains.includes(domain) && (
                    <Button
                      size="small"
                      variant="text"
                      className="shrink-0"
                      sx={{ minWidth: 0, py: 0 }}
                      disabled={busy}
                      onClick={() => addDomain(domain)}
                      data-testid={`config-feed-add-domain-${domain === ANY_DOMAIN ? 'any' : domain}`}
                    >
                      {t('settings.configFeed.addKnownDomain', 'Add {{domain}}', { domain })}
                    </Button>
                  )}
                </li>
              ))}
            </ul>
          </div>
        </fieldset>

        <fieldset>
          <legend className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('settings.configFeed.keys', 'Signing keys')}</legend>
          <p className="mt-1 text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>
            {t('settings.configFeed.keysHint', 'Releases are verified only with the Ed25519 keys listed here. config-feed keygen prints both values.')}
          </p>
          {keys.length > 0 && (
            <ul className="mt-2 space-y-1">
              {keys.map((key) => (
                <li key={key.kid} className="flex items-center gap-2">
                  <code dir="ltr" className="min-w-0 flex-1 break-all text-xs" style={{ color: 'var(--cp-text)' }}>{key.kid}</code>
                  <IconButton
                    size="small"
                    disabled={busy}
                    aria-label={t('settings.configFeed.removeKey', 'Remove key {{kid}}', { kid: key.kid })}
                    onClick={() => setKeys((current) => current.filter((item) => item.kid !== key.kid))}
                  >
                    <Trash2 size={16} />
                  </IconButton>
                </li>
              ))}
            </ul>
          )}
          <div className="mt-2 space-y-2">
            <TextField
              fullWidth
              size="small"
              label={t('settings.configFeed.kid', 'Key ID (kid)')}
              placeholder={didText ? `${didText}#feed-1` : 'did:web:example.com#feed-1'}
              value={kid}
              disabled={busy}
              error={!!kidError}
              helperText={kidError ?? undefined}
              onChange={(event) => setKid(event.target.value)}
              slotProps={{ htmlInput: { dir: 'ltr', spellCheck: false, 'data-testid': 'config-feed-key-kid' } }}
            />
            <TextField
              fullWidth
              multiline
              minRows={2}
              size="small"
              label={t('settings.configFeed.jwk', 'Public key (JWK)')}
              placeholder='{"kty":"OKP","crv":"Ed25519","x":"…"}'
              value={jwkText}
              disabled={busy}
              error={!!jwkError}
              helperText={jwkError ?? undefined}
              onChange={(event) => pasteKey(event.target.value)}
              slotProps={{ htmlInput: { dir: 'ltr', spellCheck: false, className: 'font-mono', 'data-testid': 'config-feed-key-jwk' } }}
            />
            <Button size="small" variant="text" startIcon={<Plus size={14} />} disabled={busy || !jwk || !!kidError || !kidText} onClick={addKey}>
              {t('settings.configFeed.addKey', 'Add key')}
            </Button>
          </div>
        </fieldset>

        {error ? <Alert severity="error">{error}</Alert> : null}
      </DialogContent>
      <DialogActions>
        <Button variant="text" disabled={busy} onClick={onClose}>{t('settings.configFeed.cancel', 'Cancel')}</Button>
        <Button variant="contained" disabled={busy || invalid} onClick={() => void save()} data-testid="config-feed-publisher-save">
          {busy ? t('settings.configFeed.saving', 'Saving…') : t('settings.configFeed.save', 'Save')}
        </Button>
      </DialogActions>
    </Dialog>
  )
}
