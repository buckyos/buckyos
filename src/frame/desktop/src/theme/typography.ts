export const fontSizeOptions = [
  { value: 'standard', label: 'Standard', scale: 1 },
  { value: 'large', label: 'Large', scale: 1.15 },
  { value: 'extraLarge', label: 'Extra large', scale: 1.3 },
] as const

export type FontSize = (typeof fontSizeOptions)[number]
export const fontSizeKey = 'buckyos.desktop.fontSize'

export function readFontSize(): FontSize {
  try {
    const saved = window.localStorage.getItem(fontSizeKey)
    return fontSizeOptions.find(size => size.value === saved) ?? fontSizeOptions[0]
  } catch {
    return fontSizeOptions[0]
  }
}

export const scaledFontSize = (px: number) => `calc(${px}px * var(--cp-font-scale, 1))`
