import { createContext } from 'react'
import type { EntityEnvelope } from '../../../api/types'

export const WallContext = createContext<{
  surfaceId: string
  canPost: boolean
  canArrange: boolean
  fullscreen: string | null
  widths: Map<string, number>
  locate?: { cell: string }
  compose(wall: string): void
  reuse(wall: string): void
  discuss(cell: EntityEnvelope, reply?: boolean): void
} | null>(null)
