import type { ReactNode } from 'react'
import { useI18n } from '../../../../i18n/provider'
import { Modal } from './Modal'

interface ConfirmDialogProps {
  open: boolean
  title: string
  message: string
  confirmLabel?: string
  confirmingLabel?: string
  confirming?: boolean
  error?: string | null
  onConfirm: () => void
  onCancel: () => void
  /** Extra content below the message, such as what the action affects. */
  children?: ReactNode
}

export function ConfirmDialog({
  open,
  title,
  message,
  confirmLabel,
  confirmingLabel,
  confirming = false,
  error,
  onConfirm,
  onCancel,
  children,
}: ConfirmDialogProps) {
  const { t } = useI18n()

  if (!open) return null

  return (
    <Modal title={title} onClose={onCancel} busy={confirming} small>
      <p className={`text-sm ${children ? 'mb-3' : 'mb-6'}`} style={{ color: 'var(--cp-muted)' }}>
        {message}
      </p>
      {children && <div className="mb-6">{children}</div>}
      <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end sm:gap-3">
        <button
          type="button"
          onClick={onCancel}
          disabled={confirming}
          className="min-h-11 px-4 py-2 rounded-lg text-sm"
          style={{ color: 'var(--cp-muted)' }}
        >
          {t('common.cancel', 'Cancel')}
        </button>
        <button
          type="button"
          onClick={onConfirm}
          disabled={confirming}
          className="min-h-11 px-4 py-2 rounded-lg text-sm font-medium disabled:opacity-60"
          style={{ background: 'var(--cp-danger)', color: '#fff' }}
        >
          {confirming ? confirmingLabel ?? t('common.deleting', 'Deleting') : confirmLabel ?? t('common.confirm', 'Confirm')}
        </button>
      </div>
      {error && (
        <div className="mt-3 text-xs" style={{ color: 'var(--cp-danger)' }}>
          {error}
        </div>
      )}
    </Modal>
  )
}
