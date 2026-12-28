import { useState, type FormEvent } from 'react'
import { Alert, Button, TextField } from '@mui/material'
import { buckyos } from 'buckyos'
import { acceptPasswordInvite, type UserInviteResponse } from '../api/user_mgr'
import { loginWithPassword } from '../auth/passwordLogin'
import { LoadingOrb } from '../components/LoadingOrb'
import { useI18n } from '../i18n/provider'

const MIN_PASSWORD_LENGTH = 8

/** The secret a password invitation's link carries in its fragment (`#s=…`). */
export function inviteLinkSecret(hash: string = window.location.hash): string {
  return new URLSearchParams(hash.replace(/^#/, '')).get('s')?.trim() ?? ''
}

/**
 * A password invitation: the recipient (who may have no BuckyOS at all) sets a display name and
 * password for the account the administrator reserved, then is signed in with that password.
 */
export function PasswordInviteForm({
  inviteId,
  secret,
  invitation,
  onActivated,
}: {
  inviteId: string
  secret: string
  invitation: UserInviteResponse
  /** The account is active but signing in failed: the page offers the sign-in page instead. */
  onActivated: (loginError: unknown) => void
}) {
  const { t } = useI18n()
  const userId = invitation.invite.target_user_id ?? ''
  const [showName, setShowName] = useState(invitation.invite.show_name ?? '')
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [fieldError, setFieldError] = useState<{ field: 'password' | 'confirm'; text: string } | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy) return
    if (password.length < MIN_PASSWORD_LENGTH) {
      setFieldError({ field: 'password', text: t('sso.firstPassword.tooShort', 'Use at least {{count}} characters.', { count: MIN_PASSWORD_LENGTH }) })
      return
    }
    if (password !== confirm) {
      setFieldError({ field: 'confirm', text: t('sso.firstPassword.mismatch', 'The two passwords do not match.') })
      return
    }
    setFieldError(null)
    setError(null)
    setBusy(true)
    const { data, error: failure } = await acceptPasswordInvite({
      inviteId,
      secret,
      passwordHash: buckyos.hashPassword(userId, password),
      showName: showName.trim() || undefined,
    })
    if (!data?.ok) {
      setBusy(false)
      setError(failure instanceof Error && failure.message
        ? failure.message
        : t('sso.userInvite.acceptFailed', 'The invitation could not be accepted. Try again.'))
      return
    }
    try {
      window.location.assign(await loginWithPassword(userId, password, new URL('/', window.location.origin).href))
    } catch (loginError) {
      setBusy(false)
      onActivated(loginError)
    }
  }

  return (
    <form className="space-y-3" onSubmit={(event) => void submit(event)} noValidate data-testid="user-invite-password-form">
      <p className="text-sm" style={{ color: 'var(--cp-muted)' }}>
        {t('sso.userInvite.passwordIntro', '{{issuer}} invites you to {{zone}}. Set your display name and a password; you then sign in with the user name below.', {
          issuer: invitation.invite.created_by,
          zone: invitation.zone_host || window.location.host,
        })}
      </p>
      <TextField
        fullWidth
        size="small"
        label={t('sso.register.userId', 'User name')}
        autoComplete="username"
        value={userId}
        slotProps={{ input: { readOnly: true } }}
        data-testid="user-invite-user-id"
      />
      <TextField
        fullWidth
        size="small"
        label={t('sso.register.showName', 'Display name (optional)')}
        autoComplete="nickname"
        value={showName}
        disabled={busy}
        onChange={(event) => setShowName(event.target.value)}
      />
      <TextField
        fullWidth
        size="small"
        type="password"
        autoComplete="new-password"
        label={t('sso.register.password', 'Password')}
        value={password}
        disabled={busy}
        error={fieldError?.field === 'password'}
        helperText={fieldError?.field === 'password' ? fieldError.text : undefined}
        onChange={(event) => setPassword(event.target.value)}
      />
      <TextField
        fullWidth
        size="small"
        type="password"
        autoComplete="new-password"
        label={t('sso.register.confirm', 'Confirm password')}
        value={confirm}
        disabled={busy}
        error={fieldError?.field === 'confirm'}
        helperText={fieldError?.field === 'confirm' ? fieldError.text : undefined}
        onChange={(event) => setConfirm(event.target.value)}
      />
      {error ? <Alert severity="error" data-testid="user-invite-error">{error}</Alert> : null}
      <Button type="submit" variant="contained" disabled={busy} data-testid="user-invite-password-submit">
        {busy ? <LoadingOrb size={18} role="progressbar" label={t('states.loading')} /> : t('sso.userInvite.passwordSubmit', 'Set password and sign in')}
      </Button>
    </form>
  )
}
