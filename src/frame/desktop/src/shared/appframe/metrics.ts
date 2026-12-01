/* ── Sizes of the mobile title row and the floating footer tabs (TODO.md §3), in CSS px ──
 *
 * The Desktop's mobile shell, the BuckyOS client and the e2e tests all read them from here.
 */

import type { HeaderKind } from './header.ts'

export const headerMetrics = {
  /** The row of the controls: avatar / back, title, the capsule on the right. */
  controlRow: 52,
  sidePadding: 12,
  button: 40,
  buttonGap: 8,
  /** A button of a capsule that holds two or three (a lone button is a circle of `button`). */
  capsuleButton: 42,
  /** The capsule's inner padding at each end when it holds several buttons. */
  capsulePad: 2,
  /** The optional second row (tabs, path, address). */
  secondRow: 44,
  /** An immersive second row floats this far below the control row. */
  secondRowGap: 8,
  /** The fade under an immersive row reaches this far below the control row. */
  fadeBelow: 16,
} as const

export const footerMetrics = {
  height: 64,
  side: 16,
  maxWidth: 480,
  /** The least space between the capsule and the bottom edge (the safe area, when it is larger). */
  minBottom: 12,
  lift: 4,
  /** Space between the end of the content and the capsule. */
  contentGap: 8,
} as const

const taskbarWidth = 56

/**
 * The system taskbar the avatar slides out (TODO.md §3.7): a floating panel down the left side, clear of the top and
 * bottom of the screen. The avatar sits on its top edge, half out of it, where the title row's avatar is.
 */
export const taskbarMetrics = {
  /** From the left edge, after the safe area: the avatar on the panel lands right over the title row's. */
  side: headerMetrics.sidePadding + headerMetrics.button / 2 - taskbarWidth / 2,
  width: taskbarWidth,
  radius: 28,
  avatar: headerMetrics.button,
  /** The rail's buttons: All apps, an App, Settings, … */
  button: 44,
  appIcon: 36,
  /** Between the panel and a card it opens beside it. */
  popupGap: 8,
} as const

/** The panel's top from the top of the screen: the middle of the title row, which the avatar is centred on. */
export function taskbarTop(safeTop: number): number {
  return safeTop + headerMetrics.controlRow / 2
}

/** The panel's bottom from the bottom edge: level with the footer capsule's. */
export function taskbarBottom(safeBottom: number): number {
  return footerBottom(safeBottom)
}

/** Height of the whole title row from the top of the screen, second row included. */
export function headerHeight(kind: HeaderKind, hasSecondRow: boolean, safeTop: number): number {
  const second = hasSecondRow ? headerMetrics.secondRow + (kind === 'immersive' ? headerMetrics.secondRowGap : 0) : 0
  return safeTop + headerMetrics.controlRow + second
}

/** How much of the page the title row covers: all of it for an immersive one, none for a standard one (the page starts below it). */
export function headerInsetTop(kind: HeaderKind, hasSecondRow: boolean, safeTop: number): number {
  return kind === 'immersive' ? headerHeight(kind, hasSecondRow, safeTop) : 0
}

/** Distance of the footer capsule from the bottom edge. */
export function footerBottom(safeBottom: number): number {
  return Math.max(safeBottom, footerMetrics.minBottom) + footerMetrics.lift
}

/** Room the content keeps free at its end for the footer; it stays while the footer is hidden, so nothing jumps. */
export function footerInset(safeBottom: number): number {
  return footerMetrics.height + footerBottom(safeBottom) + footerMetrics.contentGap
}
