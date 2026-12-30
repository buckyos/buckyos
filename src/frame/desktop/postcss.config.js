import autoprefixer from 'autoprefixer'
import tailwindcss from 'tailwindcss'

const desktopTypography = {
  postcssPlugin: 'desktop-typography',
  Declaration(decl) {
    if (decl.prop !== 'font-size' && decl.prop !== 'line-height') return
    if (!/^\d*\.?\d+(?:px|rem)$/.test(decl.value)) return
    if (decl.source?.input.file?.includes('node_modules')) return
    decl.value = `calc(${decl.value} * var(--cp-font-scale, 1))`
  },
}

export default {
  plugins: [tailwindcss(), desktopTypography, autoprefixer()],
}
