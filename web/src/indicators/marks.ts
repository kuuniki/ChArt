/** Signs at single bars: arrows, triangles, dots, words. */
import { font, onto } from './ink'
import { colorAt, span, type Drawn, type OutputStyle, type View } from './paint'
import type { Sign } from './types'

/** In pixels, for the sizes 1 to 5 of the engine. */
const SIZES = [0, 7, 9, 12, 17, 24]
const WORDS = [10.5, 9, 10, 11.5, 15, 20]

const TURNED: Partial<Record<Sign, Sign>> = { up: 'down', down: 'up', arrowup: 'arrowdown', arrowdown: 'arrowup' }
/** A sign as it looks on the pane: on a flipped scale the pointed ones turn over, to go on pointing at their bar. */
export const turned = (kind: Sign, flip: boolean): Sign => (flip ? (TURNED[kind] ?? kind) : kind)

/** How far the signs above and below each bar reach already, so that the next one does not cover them. */
export type Stack = Map<number, number>

export function marks(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, style: OutputStyle, stack: Stack): void {
  const mark = style.mark
  if (!mark) return
  const col = d.cols[k]!
  const { offset, from, to } = span(d, view, k, style.last)
  const color = colorAt(d, k)
  const { ratio } = view
  // On a flipped scale what stood over a bar stands under it, and the other way round.
  const turn = view.flip ? -1 : 1
  const room = view.spacing / ratio
  const size = (SIZES[mark.size] || Math.max(5, Math.min(11, room * 0.8))) * ratio
  const cramped = room < 3.5
  const [char, ...rest] = mark.sign === 'char' ? mark.text.split('\n') : ['', ...mark.text.split('\n')]
  const lines = rest.filter((line, i) => line || i < rest.length - 1)
  const words = lines.join('') !== ''
  const letter = WORDS[mark.size]! * ratio
  for (let i = from; i <= to; i++) {
    const j = i - offset
    const v = col[j]!
    if (Number.isNaN(v)) continue
    const paint = color(j)
    if (!paint) continue
    const bar = d.bars[i]
    const x = view.x(i)
    let y: number
    // 1 when the sign grows downwards from its place, -1 upwards.
    let way = 0
    const key = mark.place === 'above' || mark.place === 'top' ? i * 2 : i * 2 + 1
    const before = stack.get(key) ?? 0
    if (mark.place === 'value') y = view.y(v)
    else {
      if (mark.place === 'top' || mark.place === 'bottom') {
        way = mark.place === 'top' ? turn : -turn
        y = (way > 0 ? 6 * ratio : view.height - 6 * ratio) + way * before
      } else {
        if (!bar) continue
        way = mark.place === 'below' ? turn : -turn
        y = view.y(mark.place === 'below' ? bar[3] : bar[2]) + way * (5 * ratio + before)
      }
      y += (way * size) / 2
    }
    let reach = size
    ctx.fillStyle = ctx.strokeStyle = paint
    if (mark.sign === 'label' && words && !cramped) {
      reach = pill(ctx, x, y - (way * size) / 2, way || -turn, lines, paint, mark.ink, letter)
    } else {
      if (mark.sign === 'char') {
        ctx.font = font(size * 1.25, true)
        ctx.textAlign = 'center'
        ctx.textBaseline = 'middle'
        ctx.fillText(char ?? '', x, y)
      } else sign(ctx, mark.sign === 'label' ? ((way || turn) < 0 ? 'down' : 'up') : turned(mark.sign, view.flip), x, y, size)
      if (words && !cramped && mark.sign !== 'label') {
        // On the far side of the sign, away from the bar.
        const side = way || -turn
        ctx.font = font(letter, true)
        ctx.textAlign = 'center'
        ctx.textBaseline = 'middle'
        ctx.fillStyle = mark.ink ?? paint
        const high = letter * 1.15
        const total = high * lines.length
        const first = side > 0 ? y + size / 2 + high * 0.6 : y - size / 2 - total + high * 0.4
        lines.forEach((line, n) => ctx.fillText(line, x, first + n * high))
        reach += total
      }
    }
    if (way) stack.set(key, before + reach + 2 * ratio)
  }
}

/** A word in a box with a small tip that points at the bar. Returns its height. */
function pill(ctx: CanvasRenderingContext2D, x: number, y: number, way: number, lines: string[], color: string, ink: string | null, letter: number): number {
  ctx.font = font(letter, true)
  const wide = Math.max(...lines.map((l) => ctx.measureText(l).width)) + letter
  const high = letter * 1.2 * lines.length + letter * 0.4
  const tip = letter * 0.4
  const top = way > 0 ? y + tip : y - tip - high
  ctx.beginPath()
  ctx.roundRect(x - wide / 2, top, wide, high, letter * 0.3)
  ctx.moveTo(x - tip, y + way * (tip + 0.5))
  ctx.lineTo(x, y)
  ctx.lineTo(x + tip, y + way * (tip + 0.5))
  ctx.fill()
  ctx.fillStyle = ink ?? onto(color)
  ctx.textAlign = 'center'
  ctx.textBaseline = 'middle'
  lines.forEach((line, n) => ctx.fillText(line, x, top + letter * 0.2 + letter * 1.2 * (n + 0.52)))
  return high + tip
}

/** One sign with its middle at x, y. */
export function sign(ctx: CanvasRenderingContext2D, kind: Sign, x: number, y: number, size: number): void {
  const r = size / 2
  ctx.lineWidth = Math.max(1, size * 0.18)
  ctx.lineCap = 'butt'
  ctx.beginPath()
  const shape = (...points: [number, number][]) => {
    points.forEach(([dx, dy], i) => (i ? ctx.lineTo(x + dx * r, y + dy * r) : ctx.moveTo(x + dx * r, y + dy * r)))
    ctx.closePath()
    ctx.fill()
  }
  switch (kind) {
    case 'up':
      return shape([0, -0.9], [1, 0.8], [-1, 0.8])
    case 'down':
      return shape([0, 0.9], [1, -0.8], [-1, -0.8])
    case 'diamond':
      return shape([0, -1], [0.8, 0], [0, 1], [-0.8, 0])
    case 'square':
      return shape([-0.85, -0.85], [0.85, -0.85], [0.85, 0.85], [-0.85, 0.85])
    case 'arrowup':
      return shape([0, -1], [0.85, 0], [0.3, 0], [0.3, 1], [-0.3, 1], [-0.3, 0], [-0.85, 0])
    case 'arrowdown':
      return shape([0, 1], [0.85, 0], [0.3, 0], [0.3, -1], [-0.3, -1], [-0.3, 0], [-0.85, 0])
    case 'flag':
      return shape([-0.8, -1], [0.9, -0.5], [-0.5, 0.05], [-0.5, 1], [-0.8, 1])
    case 'dot':
      ctx.arc(x, y, r * 0.85, 0, 2 * Math.PI)
      return ctx.fill()
    case 'cross':
      ctx.moveTo(x - r, y)
      ctx.lineTo(x + r, y)
      ctx.moveTo(x, y - r)
      ctx.lineTo(x, y + r)
      return ctx.stroke()
    default:
      ctx.moveTo(x - r * 0.8, y - r * 0.8)
      ctx.lineTo(x + r * 0.8, y + r * 0.8)
      ctx.moveTo(x + r * 0.8, y - r * 0.8)
      ctx.lineTo(x - r * 0.8, y + r * 0.8)
      ctx.stroke()
  }
}
