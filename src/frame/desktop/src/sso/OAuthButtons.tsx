import type { PublicOAuthSource } from 'buckyos'
import { useState } from 'react'
import { Alert, Button } from '@mui/material'
import { beginOAuthLogin, type LoginPurpose } from '../api/sso'
import { useSignInAction, type SignInAction } from './useSignInAction'
import { useI18n } from '../i18n/provider'

export function OAuthButtons(
  { sources, purpose, redirectUrl, inviteId, sharedAction }: {
    sources: PublicOAuthSource[]
    purpose: LoginPurpose
    redirectUrl: string
    inviteId?: string
    sharedAction?: SignInAction
  },
) {
  const { t } = useI18n()
  const action = useSignInAction(sharedAction)
  const busy = !!action.pending
  const [failed, setFailed] = useState(false)
  const start = async (id: string) => {
    if (!action.start('oauth')) return
    setFailed(false)
    const { data } = await beginOAuthLogin(id, redirectUrl, purpose, inviteId)
    if (data?.status === 'redirect') window.location.assign(data.url)
    else {
      setFailed(true)
      action.finish()
    }
  }
  if (!sources.length) return null
  return (
    <div className='space-y-2' aria-label={t('sso.sources', 'Login from')}>
      {sources.map((source) => (
        <Button
          key={source.id}
          fullWidth
          type='button'
          variant='outlined'
          disabled={busy}
          onClick={() => void start(source.id)}
        >
          {t('sso.source.button', 'Continue with {{source}}', { source: source.display_name })}
        </Button>
      ))}
      {failed && (
        <Alert severity='error'>{t('sso.source.failed', 'Sign-in could not start. Please try again.')}</Alert>
      )}
    </div>
  )
}
