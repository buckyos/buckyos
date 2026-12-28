/** Elapsed time as `mm:ss` (`h:mm:ss` from an hour on); `full`: always with the hours. */
export function clockText(ms: number, full = false): string {
  const s = Math.max(0, Math.floor(ms / 1000))
  const pad = (n: number) => String(n).padStart(2, '0')
  const h = Math.floor(s / 3600)
  const rest = `${pad(Math.floor((s % 3600) / 60))}:${pad(s % 60)}`
  return full ? `${pad(h)}:${rest}` : h ? `${h}:${rest}` : rest
}
