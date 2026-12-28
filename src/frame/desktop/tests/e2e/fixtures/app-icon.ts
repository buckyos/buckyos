import { createElement } from 'react'
import { flushSync } from 'react-dom'
import { createRoot } from 'react-dom/client'
import { AppIcon } from '../../../src/components/DesktopVisuals'

const root = createRoot(document.getElementById('root')!)

export function renderIcon(iconUrl: string | null, iconKey: string, copies: number) {
  const icons = iconUrl && Array.from({ length: copies }, (_, key) => createElement(AppIcon, { key, iconUrl, iconKey }))
  flushSync(() => root.render(icons))
}
