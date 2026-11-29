/** A time in the user's own time zone, with the zone named (P5). */
export function formatScheduled(at: number, locale: string) {
  return new Intl.DateTimeFormat(locale, { weekday: 'short', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', timeZoneName: 'short' }).format(at)
}
