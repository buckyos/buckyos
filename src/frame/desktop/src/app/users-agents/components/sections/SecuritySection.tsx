/* ── Security & account section ── */

import { useState, type FormEvent } from 'react'
import { Shield, Key } from 'lucide-react'
import { Alert, Button, Dialog, DialogActions, DialogContent, DialogTitle, TextField } from '@mui/material'
import { buckyos } from 'buckyos'
import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useI18n } from '../../../../i18n/provider'
import { changeUserPassword } from '../../../../api/user_mgr'
import { sudoByPassword, sudoErrorText } from '../../../../components/sudo'
import { errorMessage } from '../../../agent-setup/model'
import type { SelfEntity } from '../../datamodel/types'

const MIN_PASSWORD_LENGTH = 8

interface SecuritySectionProps {
  userId: string
  role: SelfEntity['role']
  canChangePassword: boolean
}

export function SecuritySection({ userId, role, canChangePassword }: SecuritySectionProps) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const [changed, setChanged] = useState(false)

  return (
    <div
      className="rounded-[22px] px-5 py-4"
      style={{
        background: 'color-mix(in srgb, var(--cp-surface-2) 40%, var(--cp-surface))',
        border: '1px solid color-mix(in srgb, var(--cp-border) 50%, transparent)',
      }}
      data-testid="self-security"
    >
      <div className="flex items-center gap-2 mb-3">
        <Shield size={16} style={{ color: 'var(--cp-accent)' }} />
        <h3
          className="font-display text-sm font-semibold"
          style={{ color: 'var(--cp-text)' }}
        >
          {t('usersAgents.security.title')}
        </h3>
      </div>

      <div className="flex items-center justify-between gap-3">
        <div className="flex items-center gap-2">
          <Key size={14} style={{ color: 'var(--cp-muted)' }} />
          <span className="text-sm" style={{ color: 'var(--cp-text)' }}>{t('usersAgents.security.password')}</span>
        </div>
        {canChangePassword ? (
          <Button size="small" variant="outlined" onClick={() => { setChanged(false); setOpen(true) }} data-testid="self-password-change">
            {t('usersAgents.security.change')}
          </Button>
        ) : (
          <span className="text-xs" style={{ color: 'var(--cp-muted)' }} data-testid="self-password-managed">
            {t('usersAgents.password.managed')}
          </span>
        )}
      </div>
      {changed ? <Alert severity="success" className="mt-3" data-testid="self-password-changed">{t('usersAgents.password.changed')}</Alert> : null}

      {open ? (
        <ChangePasswordDialog
          userId={userId}
          sudoUserId={role !== 'limited' ? userId : null}
          onClose={() => setOpen(false)}
          onChanged={() => { setOpen(false); setChanged(true) }}
        />
      ) : null}
    </div>
  )
}

/**
 * Sets `userId`'s password. `sudoUserId` re-proves its own password for a sudo
 * session first: the account itself, or the administrator resetting another
 * account's password; `null` for a Limited account changing its own.
 */
export function ChangePasswordDialog({ userId, sudoUserId, title, testIdPrefix = 'self-password', onClose, onChanged }: {
  userId: string
  sudoUserId: string | null
  title?: string
  testIdPrefix?: string
  onClose: () => void
  onChanged: () => void
}) {
  const { t } = useI18n()
  const askCurrent = sudoUserId !== null
  const forOther = sudoUserId !== null && sudoUserId !== userId
  const heading = title ?? t('usersAgents.password.title')
  const titleId = `${testIdPrefix}-title`
  const [current, setCurrent] = useState('')
  const [next, setNext] = useState('')
  const [again, setAgain] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy) return
    if (next.length < MIN_PASSWORD_LENGTH) {
      setError(t('usersAgents.password.tooShort', undefined, { count: MIN_PASSWORD_LENGTH }))
      return
    }
    if (next !== again) {
      setError(t('usersAgents.password.mismatch'))
      return
    }
    setBusy(true)
    setError(null)
    let sessionToken: string | undefined
    if (askCurrent) {
      try {
        sessionToken = (await sudoByPassword({ username: sudoUserId, password: current, appid: 'control-panel', aud: 'system-config' })).sessionToken
      } catch (failure) {
        setCurrent('')
        setError(sudoErrorText(t, failure))
        setBusy(false)
        return
      }
    }
    const { data, error: failure } = await changeUserPassword(
      { ...(forOther ? { userId } : {}), newPasswordHash: buckyos.hashPassword(userId, next) },
      sessionToken ? { sessionToken } : {},
    )
    if (!data?.ok) {
      setError(t('usersAgents.password.failed', undefined, { reason: errorMessage(failure ?? 'user.change_password failed') }))
      setBusy(false)
      return
    }
    onChanged()
  }

  return (
    <Dialog open onClose={busy ? undefined : onClose} fullWidth maxWidth="xs" aria-labelledby={titleId}>
      <form onSubmit={(event) => void submit(event)} data-testid={`${testIdPrefix}-dialog`}>
        <DialogTitle id={titleId}>{heading}</DialogTitle>
        <DialogContent>
          <div className="flex flex-col gap-3 pt-1">
            {askCurrent ? (
              <TextField
                type="password"
                label={forOther ? t('usersAgents.password.yours') : t('usersAgents.password.current')}
                helperText={forOther ? t('usersAgents.password.yoursHint', undefined, { name: sudoUserId }) : undefined}
                value={current}
                autoFocus
                autoComplete="current-password"
                inputProps={{ 'data-testid': `${testIdPrefix}-current` }}
                onChange={(event) => setCurrent(event.target.value)}
              />
            ) : null}
            <TextField
              type="password"
              label={t('usersAgents.password.new')}
              value={next}
              autoFocus={!askCurrent}
              autoComplete="new-password"
              helperText={t('usersAgents.password.tooShort', undefined, { count: MIN_PASSWORD_LENGTH })}
              inputProps={{ 'data-testid': `${testIdPrefix}-new` }}
              onChange={(event) => setNext(event.target.value)}
            />
            <TextField
              type="password"
              label={t('usersAgents.password.again')}
              value={again}
              autoComplete="new-password"
              inputProps={{ 'data-testid': `${testIdPrefix}-again` }}
              onChange={(event) => setAgain(event.target.value)}
            />
            {error ? <Alert severity="error" data-testid={`${testIdPrefix}-error`}>{error}</Alert> : null}
          </div>
        </DialogContent>
        <DialogActions>
          <Button variant="text" disabled={busy} onClick={onClose}>{t('common.cancel')}</Button>
          <Button
            type="submit"
            disabled={busy || (askCurrent && !current) || !next || !again}
            aria-busy={busy}
            startIcon={busy ? <LoadingOrb size={13} decorative /> : undefined}
            data-testid={`${testIdPrefix}-submit`}
          >
            {heading}
          </Button>
        </DialogActions>
      </form>
    </Dialog>
  )
}
