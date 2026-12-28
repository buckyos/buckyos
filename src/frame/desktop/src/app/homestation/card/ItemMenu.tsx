import { MoreHorizontal } from 'lucide-react'
import { forwardRef, useImperativeHandle, useRef, useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import type { CardView } from '../datamodel/types'
import { Menu } from '../ui/Popover'
import { useItemMenuItems } from './itemMenuItems'

export interface ItemMenuHandle {
  open: () => void
}

export const ItemMenu = forwardRef<ItemMenuHandle, { view: CardView; allowOwnerActions?: boolean }>(function ItemMenu({ view, allowOwnerActions = true }, ref) {
  const { t } = useI18n()
  const buttonRef = useRef<HTMLButtonElement>(null)
  const [anchor, setAnchor] = useState<HTMLElement | null>(null)

  useImperativeHandle(ref, () => ({ open: () => setAnchor(buttonRef.current) }), [])

  const items = useItemMenuItems(view, allowOwnerActions)

  return (
    <>
      <button
        ref={buttonRef}
        type="button"
        className="hs-icon-btn -my-2 -mr-2"
        aria-label={t('homestation.menu.more', 'More actions')}
        aria-haspopup="menu"
        aria-expanded={!!anchor}
        data-testid="hs-card-more"
        onClick={event => {
          event.stopPropagation()
          setAnchor(anchor ? null : event.currentTarget)
        }}
      >
        <MoreHorizontal size={18} />
      </button>
      <Menu anchor={anchor} open={!!anchor} onClose={() => setAnchor(null)} items={items} label={t('homestation.menu.more', 'More actions')} testId="hs-card-menu" />
    </>
  )
})
