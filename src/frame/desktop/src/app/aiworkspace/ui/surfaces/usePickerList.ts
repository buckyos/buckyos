import { useRef } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'

export function usePickerList(count: number, estimateSize: (index: number) => number, getItemKey?: (index: number) => string) {
  const listRef = useRef<HTMLDivElement>(null)
  // eslint-disable-next-line react-hooks/incompatible-library -- TanStack Virtual returns unstable functions by design; nothing here is memoised on them.
  const virtualizer = useVirtualizer({ count, getScrollElement: () => listRef.current, estimateSize, getItemKey, overscan: 12 })
  return { listRef, virtualizer }
}
