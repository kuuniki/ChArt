import type { DrawingUtils, IPrimitivePaneRenderer } from 'lightweight-charts'
import type { Box } from './geometry'
import { GROUND, labelPad, lineHeight, type Shape } from './tools'
import type { LineLook, Px } from './types'

export type Target = Parameters<IPrimitivePaneRenderer['draw']>[0]
export type { DrawingUtils }

export const FONT = "'Atkinson Hyperlegible Next Variable', sans-serif"
export const fontOf = (size: number): string => `${size}px ${FONT}`

const widths = new Map<string, number>()
let ruler: CanvasRenderingContext2D | null | undefined
/** A canvas takes the style of its digits from the page, so the one that measures must be on it too. */
function makeRuler(): CanvasRenderingContext2D | null {
  if (typeof document === 'undefined') return null
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = 1
  // At the top left corner: after everything else it would make the page a pixel taller than the screen.
  canvas.style.cssText = 'position:absolute;top:0;left:0;visibility:hidden;pointer-events:none'
  canvas.setAttribute('aria-hidden', 'true')
  document.body.append(canvas)
  return canvas.getContext('2d')
}
/** Text width in px. Remembered, because labels are measured on every pan. */
export function textWidth(text: string, size: number): number {
  const key = `${size}|${text}`
  let w = widths.get(key)
  if (w === undefined) {
    if (ruler === undefined) ruler = makeRuler()
    if (ruler) {
      ruler.font = fontOf(size)
      w = ruler.measureText(text).width
    } else w = text.length * size * 0.55
    if (widths.size > 2000) widths.clear()
    widths.set(key, w)
  }
  return w
}
/** Call when the web font has arrived: widths measured before that belong to the fallback font. */
export const forgetWidths = (): void => widths.clear()

const DASH: Record<LineLook, (w: number) => number[]> = {
  solid: () => [],
  dashed: (w) => [4 + w * 2, 3 + w * 1.5],
  dotted: (w) => [w, w * 2 + 1],
}

function trace(g: CanvasRenderingContext2D, pts: readonly Px[], smooth: boolean): void {
  g.beginPath()
  g.moveTo(pts[0]!.x, pts[0]!.y)
  if (!smooth || pts.length < 3) {
    for (let i = 1; i < pts.length; i++) g.lineTo(pts[i]!.x, pts[i]!.y)
    return
  }
  for (let i = 1; i < pts.length - 1; i++) {
    const p = pts[i]!
    const q = pts[i + 1]!
    if (i === pts.length - 2) g.quadraticCurveTo(p.x, p.y, q.x, q.y)
    else g.quadraticCurveTo(p.x, p.y, (p.x + q.x) / 2, (p.y + q.y) / 2)
  }
}

/** Straight horizontal and vertical lines are moved onto whole device pixels, or they blur. */
function crisp(pts: readonly Px[], width: number, ratio: number): readonly Px[] {
  const a = pts[0]!
  const b = pts[1]!
  if (pts.length !== 2 || (a.x !== b.x && a.y !== b.y)) return pts
  const half = Math.round(width * ratio) % 2 ? 0.5 : 0
  const fit = (n: number) => (Math.floor(n * ratio) + half) / ratio
  return a.y === b.y ? [{ x: a.x, y: fit(a.y) }, { x: b.x, y: fit(b.y) }] : [{ x: fit(a.x), y: a.y }, { x: fit(b.x), y: b.y }]
}

export function paint(g: CanvasRenderingContext2D, shapes: readonly Shape[], ratio: number): void {
  for (const s of shapes) {
    if (s.t === 'area') {
      g.globalAlpha = s.alpha
      g.fillStyle = s.color
      trace(g, s.pts, false)
      g.fill()
    } else if (s.t === 'line') {
      g.globalAlpha = s.alpha ?? 1
      g.strokeStyle = s.color
      g.lineWidth = s.width
      g.lineJoin = 'round'
      g.lineCap = s.look === 'solid' ? 'round' : 'butt'
      g.setLineDash(DASH[s.look](s.width))
      trace(g, crisp(s.pts, s.width, ratio), s.smooth ?? false)
      g.stroke()
    } else {
      g.globalAlpha = 1
      const pad = labelPad(s)
      if (s.back) {
        g.fillStyle = s.back
        g.beginPath()
        g.roundRect(s.box.x0, s.box.y0, s.box.x1 - s.box.x0, s.box.y1 - s.box.y0, 3)
        g.fill()
      }
      g.fillStyle = s.color
      g.font = fontOf(s.size)
      g.textBaseline = 'middle'
      g.textAlign = s.h
      const x = s.h === 'left' ? s.box.x0 + pad : s.h === 'right' ? s.box.x1 - pad : (s.box.x0 + s.box.x1) / 2
      const at = (i: number) => s.box.y0 + pad + (i + 0.5) * lineHeight(s.size) + 0.5
      if (s.edge) {
        g.strokeStyle = GROUND
        g.lineWidth = 3
        g.lineJoin = 'round'
        g.setLineDash([])
        s.lines.forEach((text, i) => g.strokeText(text, x, at(i)))
      }
      s.lines.forEach((text, i) => g.fillText(text, x, at(i)))
    }
  }
  g.globalAlpha = 1
  g.setLineDash([])
}

export function boundsOf(shapes: readonly Shape[]): Box {
  const b = { x0: Infinity, y0: Infinity, x1: -Infinity, y1: -Infinity }
  const add = (x: number, y: number) => {
    if (x < b.x0) b.x0 = x
    if (x > b.x1) b.x1 = x
    if (y < b.y0) b.y0 = y
    if (y > b.y1) b.y1 = y
  }
  for (const s of shapes) {
    if (s.t === 'label') {
      add(s.box.x0, s.box.y0)
      add(s.box.x1, s.box.y1)
    } else for (const p of s.pts) add(p.x, p.y)
  }
  return b
}
