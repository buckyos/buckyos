/* ── DIDs of other Zones that sign in as this account (another Zone's AICC using this Zone's AI) ── */

import { useEffect, useState } from 'react'
import { Alert, Button, IconButton, TextField } from '@mui/material'
import { Link2, X } from 'lucide-react'
import { addDidBinding, listDidBindings, removeDidBinding, type DidBinding } from '../../../../api/user_mgr'
import { errorMessage } from '../../../agent-setup/model'
import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useI18n } from '../../../../i18n/provider'
import { useViewerIsAdmin } from '../../hooks/use-users-agents-store'
import type { LocalUserEntity } from '../../datamodel/types'

export function DidBindingsSection({ user }: { user: LocalUserEntity }) {
  const { t } = useI18n()
  const isAdmin = useViewerIsAdmin()
  const [bindings, setBindings] = useState<DidBinding[] | null>(null)
  const [did, setDid] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const [generation, setGeneration] = useState(0)

  useEffect(() => {
    if (!isAdmin) return
    let live = true
    void listDidBindings(user.id).then(({ data, error: failure }) => {
      if (!live) return
      if (failure) setError(t('usersAgents.didBinding.loadFailed', undefined, { reason: errorMessage(failure) }))
      else setBindings(data?.bindings ?? [])
    })
    return () => { live = false }
  }, [isAdmin, user.id, generation, t])

  if (!isAdmin) return null

  const run = async (change: () => Promise<{ error: unknown }>) => {
    setBusy(true)
    setError(null)
    const { error: failure } = await change()
    setBusy(false)
    if (failure) {
      setError(t('usersAgents.error.change', undefined, { reason: errorMessage(failure) }))
      return false
    }
    setGeneration((value) => value + 1)
    return true
  }

  return (
    <div
      className="rounded-[22px] px-5 py-4"
      style={{
        background: 'color-mix(in srgb, var(--cp-surface-2) 40%, var(--cp-surface))',
        border: '1px solid color-mix(in srgb, var(--cp-border) 50%, transparent)',
      }}
      data-testid="user-did-bindings"
    >
      <div className="mb-2 flex items-center justify-between gap-2">
        <h3 className="font-display text-sm font-semibold" style={{ color: 'var(--cp-text)' }}>
          {t('usersAgents.didBinding.title')}
        </h3>
        {busy ? <LoadingOrb size={14} role="progressbar" label={t('states.loading')} /> : null}
      </div>
      <p className="mb-3 text-[12px]" style={{ color: 'var(--cp-muted)' }}>{t('usersAgents.didBinding.hint')}</p>
      {error && <Alert severity="error" className="mb-2">{error}</Alert>}
      <div className="space-y-1.5">
        {(bindings ?? []).map((binding) => (
          <div key={binding.did} className="flex items-center gap-2" data-testid="user-did-binding">
            <Link2 size={14} style={{ color: 'var(--cp-muted)' }} />
            <span className="min-w-0 flex-1 break-all text-sm" style={{ color: 'var(--cp-text)' }}>{binding.did}</span>
            <IconButton
              size="small"
              disabled={busy}
              aria-label={t('usersAgents.didBinding.remove', undefined, { did: binding.did })}
              onClick={() => {
                if (window.confirm(t('usersAgents.didBinding.removeConfirm', undefined, { did: binding.did }))) void run(() => removeDidBinding(binding.did))
              }}
            >
              <X size={14} />
            </IconButton>
          </div>
        ))}
        {bindings && bindings.length === 0 && <p className="text-sm" style={{ color: 'var(--cp-muted)' }}>{t('usersAgents.didBinding.none')}</p>}
      </div>
      <div className="mt-3 flex items-start gap-2">
        <TextField
          size="small"
          fullWidth
          value={did}
          placeholder="did:web:zone-b.example.com"
          onChange={(event) => setDid(event.target.value)}
          inputProps={{ 'data-testid': 'user-did-binding-input', 'aria-label': t('usersAgents.didBinding.add') }}
        />
        <Button
          size="small"
          variant="outlined"
          disabled={busy || !did.trim()}
          onClick={() => void run(() => addDidBinding(user.id, did.trim())).then((ok) => { if (ok) setDid('') })}
        >
          {t('usersAgents.didBinding.add')}
        </Button>
      </div>
    </div>
  )
}
