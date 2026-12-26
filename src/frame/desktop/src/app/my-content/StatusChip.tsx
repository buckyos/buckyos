import { useI18n } from '../../i18n/provider'
import type { ShareInfo } from '../../api/shares'
import { shareStatus, shareStatusLabel } from '../../sysdlg/shareFormat'

/** Status as text with a quiet border cue; color never carries it alone. */
export function StatusChip({ share }: { share: ShareInfo }) {
  const { t } = useI18n()
  return <span className="mc-chip" data-status={shareStatus(share)} data-testid="mc-status">{shareStatusLabel(t, share)}</span>
}
