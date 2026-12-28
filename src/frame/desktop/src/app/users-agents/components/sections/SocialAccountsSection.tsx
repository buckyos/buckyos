/* ── Social account management section ── */

import { useState } from 'react'
import { AlertCircle, Check, Clock, Eye, EyeOff, Plus, Trash2 } from 'lucide-react'
import { Alert, Button, Dialog, DialogActions, DialogContent, DialogTitle, IconButton, TextField } from '@mui/material'
import type { SocialAccount } from '../../datamodel/types'
import { useUsersAgentsStore } from '../../hooks/use-users-agents-store'
import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useI18n } from '../../../../i18n/provider'
import { errorMessage, isTelegramAccountId } from '../../../agent-setup/model'

interface SocialAccountsSectionProps {
  accounts: SocialAccount[]
  /** The signed-in user's own page: Telegram, stored by the control panel as the Owner identity, can be added and removed. */
  ownProfile?: boolean
}

const statusIcon = {
  active: Check,
  pending: Clock,
  error: AlertCircle,
}

const statusColor = {
  active: 'var(--cp-success)',
  pending: 'var(--cp-warning)',
  error: 'var(--cp-danger)',
}

export function SocialAccountsSection({ accounts, ownProfile = false }: SocialAccountsSectionProps) {
  const { t } = useI18n()
  const [open, setOpen] = useState(false)
  const [telegramId, setTelegramId] = useState('')
  const [saving, setSaving] = useState(false)
  const [dialogError, setDialogError] = useState<string | null>(null)
  const [removing, setRemoving] = useState<string | null>(null)
  const [removeError, setRemoveError] = useState<string | null>(null)
  const store = useUsersAgentsStore()
  const canAddTelegram = ownProfile && !accounts.some((account) => account.platform === 'telegram')

  const closeDialog = () => {
    if (saving) return
    setOpen(false)
    setTelegramId('')
    setDialogError(null)
  }

  const saveTelegram = async () => {
    if (!isTelegramAccountId(telegramId) || saving) return
    setSaving(true)
    setDialogError(null)
    const error = await store.addOwnTelegram(telegramId)
    setSaving(false)
    if (error) {
      setDialogError(t('usersAgents.social.saveFailed', undefined, { detail: errorMessage(error) }))
      return
    }
    setOpen(false)
    setTelegramId('')
  }

  const handleRemove = async (account: SocialAccount) => {
    setRemoving(account.id)
    setRemoveError(null)
    const error = await store.removeOwnTelegram()
    setRemoving(null)
    if (error) setRemoveError(t('usersAgents.social.removeFailed', undefined, { detail: errorMessage(error) }))
  }

  const telegramIdInvalid = telegramId.trim().length > 0 && !isTelegramAccountId(telegramId)

  return (
    <div
      className="rounded-[22px] px-5 py-4"
      data-testid="social-accounts"
      style={{
        background: 'color-mix(in srgb, var(--cp-surface-2) 40%, var(--cp-surface))',
        border: '1px solid color-mix(in srgb, var(--cp-border) 50%, transparent)',
      }}
    >
      <div className="flex items-center justify-between mb-3">
        <div className="flex items-center gap-2">
          <Eye size={16} style={{ color: 'var(--cp-accent)' }} />
          <h3
            className="font-display text-sm font-semibold"
            style={{ color: 'var(--cp-text)' }}
          >
            {t('usersAgents.social.title')}
          </h3>
        </div>
        {canAddTelegram && (
          <Button
            size="small"
            startIcon={<Plus size={14} />}
            variant="text"
            onClick={() => setOpen(true)}
            data-testid="social-add-telegram"
          >
            {t('usersAgents.social.addTelegram')}
          </Button>
        )}
      </div>

      {removeError ? <Alert severity="error" className="mb-3">{removeError}</Alert> : null}

      {accounts.length === 0 ? (
        <div className="text-sm py-3" style={{ color: 'var(--cp-muted)' }}>
          {t('usersAgents.social.empty')}
        </div>
      ) : (
        <div className="space-y-2">
          {accounts.map((account) => {
            const StatusIcon = statusIcon[account.status]
            const color = statusColor[account.status]
            return (
              <div
                key={account.id}
                data-platform={account.platform}
                className="flex flex-col gap-2 px-3 py-2.5 rounded-[14px] sm:flex-row sm:items-center"
                style={{
                  background: 'color-mix(in srgb, var(--cp-surface) 80%, transparent)',
                  border: '1px solid color-mix(in srgb, var(--cp-border) 40%, transparent)',
                }}
              >
                <div
                  className="shrink-0 flex items-center justify-center rounded-full"
                  style={{
                    width: 28,
                    height: 28,
                    background: `color-mix(in srgb, ${color} 14%, var(--cp-surface))`,
                    color,
                  }}
                >
                  <StatusIcon size={14} />
                </div>

                <div className="flex-1 min-w-0">
                  <div className="text-sm font-medium capitalize" style={{ color: 'var(--cp-text)' }}>
                    {account.platform}
                  </div>
                  <div className="text-[11px] truncate" style={{ color: 'var(--cp-muted)' }}>
                    {account.displayId}
                  </div>
                </div>

                <div className="flex items-center justify-between gap-2 sm:justify-end">
                  <span
                    className="inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[10px] font-semibold"
                    style={{
                      background: account.isPublic
                        ? 'color-mix(in srgb, var(--cp-success) 14%, transparent)'
                        : 'color-mix(in srgb, var(--cp-muted) 14%, transparent)',
                      color: account.isPublic ? 'var(--cp-success)' : 'var(--cp-muted)',
                    }}
                  >
                    {account.isPublic ? <Eye size={11} /> : <EyeOff size={11} />}
                    {account.isPublic ? t('usersAgents.social.public') : t('usersAgents.social.private')}
                  </span>

                  {account.lastSyncAt && (
                    <span className="text-[10px] shrink-0" style={{ color: 'var(--cp-muted)' }}>
                      {new Date(account.lastSyncAt).toLocaleDateString()}
                    </span>
                  )}

                  {ownProfile && account.platform === 'telegram' && (
                    <IconButton
                      size="small"
                      aria-label={t('usersAgents.social.remove', undefined, { platform: account.platform })}
                      disabled={removing === account.id}
                      aria-busy={removing === account.id}
                      onClick={() => void handleRemove(account)}
                    >
                      {removing === account.id ? <LoadingOrb size={12} decorative /> : <Trash2 size={12} />}
                    </IconButton>
                  )}
                </div>
              </div>
            )
          })}
        </div>
      )}

      <Dialog open={open} onClose={closeDialog} fullWidth maxWidth="xs">
        <DialogTitle>{t('usersAgents.social.telegramTitle')}</DialogTitle>
        <DialogContent>
          <div className="space-y-3 pt-1">
            <p className="text-sm leading-6" style={{ color: 'var(--cp-muted)' }}>{t('usersAgents.social.telegramBody')}</p>
            <TextField
              label={t('usersAgents.social.telegramId')}
              value={telegramId}
              autoFocus
              autoComplete="off"
              inputProps={{ inputMode: 'numeric', 'data-testid': 'social-telegram-id' }}
              error={telegramIdInvalid}
              helperText={telegramIdInvalid ? t('usersAgents.social.telegramIdInvalid') : t('usersAgents.social.telegramIdHint')}
              onChange={(event) => setTelegramId(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter') void saveTelegram()
              }}
            />
            {dialogError ? <Alert severity="error">{dialogError}</Alert> : null}
          </div>
        </DialogContent>
        <DialogActions>
          <Button variant="text" disabled={saving} onClick={closeDialog}>{t('common.cancel')}</Button>
          <Button
            disabled={saving || !isTelegramAccountId(telegramId)}
            aria-busy={saving}
            startIcon={saving ? <LoadingOrb size={13} decorative /> : undefined}
            onClick={() => void saveTelegram()}
          >
            {t('common.save')}
          </Button>
        </DialogActions>
      </Dialog>
    </div>
  )
}
