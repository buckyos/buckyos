import { useLayoutEffect, useRef } from 'react'
import { localTime, paper, print, renderStamp, type Postcard } from './postcardPrint'

export function PostcardPreview({ card, stampOnly, animating = false, className }: {
  card: Postcard; stampOnly?: boolean; animating?: boolean; className?: string
}) {
  const ref = useRef<HTMLCanvasElement>(null)
  const buffer = useRef<{ paper?: HTMLCanvasElement; stamp?: HTMLCanvasElement }>({})
  const started = useRef<number | null>(null)
  useLayoutEffect(() => {
    const g = ref.current?.getContext('2d')
    if (!g) return
    if (stampOnly) {
      renderStamp(card, g.canvas)
      return
    }
    const stamp = buffer.current.stamp = renderStamp(card, buffer.current.stamp)
    const base = buffer.current.paper = paper(card, buffer.current.paper)
    if (!animating || window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      started.current = null
      print(g, card, base, stamp)
      return
    }
    const start = started.current ??= performance.now()
    let frame = 0
    const animate = (now: number) => {
      const t = Math.max(0, Math.min(1, (now - start) / 340))
      const scale = t < .68 ? 1.7 - .76 * (t / .68) ** 2 : 1 - .06 * ((1 - t) / .32) ** 2
      print(g, card, base, stamp, scale, Math.min(1, t * 4))
      if (t < 1) frame = requestAnimationFrame(animate)
    }
    animate(performance.now())
    return () => cancelAnimationFrame(frame)
  }, [card, stampOnly, animating])
  const { date, time } = localTime(card.at, card.tz)
  return <canvas ref={ref} width={stampOnly ? 600 : 1200} height={stampOnly ? 600 : 1280} className={className}
    aria-label={[card.name, card.action, date, time, card.tz].join(' ')}
    style={stampOnly ? { backgroundColor: card.palette.paper } : undefined} />
}
