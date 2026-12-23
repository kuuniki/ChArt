import type { BarTuple } from '../lib/types'
import type { Extras, Fill, Meta, Output } from './types'

export interface OutputStyle {
  color: string
  down: string
  width: number
  off: boolean
}

export interface Drawn {
  meta: Meta
  /** One column per output; only the first `n` numbers count. */
  cols: Float64Array[]
  n: number
  bars: readonly BarTuple[]
  extras: Extras
  styles: OutputStyle[]
}

/** Where things are, in device pixels. `from` and `to` are bar numbers and may lie outside the data. */
export interface View {
  from: number
  to: number
  x: (i: number) => number
  y: (value: number) => number
  spacing: number
  width: number
  height: number
  ratio: number
}

const FAINT = 0.09

export function paintFills(ctx: CanvasRenderingContext2D, d: Drawn, view: View): void {
  for (const fill of d.meta.fills) paintFill(ctx, d, view, fill)
}

export function paintLines(ctx: CanvasRenderingContext2D, d: Drawn, view: View): void {
  paintLevels(ctx, d.meta, view)
  ctx.lineJoin = 'round'
  ctx.lineCap = 'butt'
  d.meta.outputs.forEach((output, k) => {
    const style = d.styles[k]!
    if (style.off) return
    if (output.plot === 'line') line(ctx, d, view, k, style)
    else if (output.plot === 'step') steps(ctx, d, view, k, output, style)
    else if (output.plot === 'dots') dots(ctx, d, view, k, style)
    else if (output.plot === 'histogram') histogram(ctx, d, view, k, output, style)
    else if (output.plot === 'segment') segment(ctx, d, view, output, style)
  })
  ctx.globalAlpha = 1
}

function paintLevels(ctx: CanvasRenderingContext2D, meta: Meta, view: View): void {
  if (!meta.levels.length) return
  ctx.strokeStyle = '#4a4256'
  ctx.lineWidth = Math.max(1, Math.floor(view.ratio))
  ctx.setLineDash([4 * view.ratio, 4 * view.ratio])
  ctx.beginPath()
  for (const level of meta.levels) {
    const y = Math.round(view.y(level.value)) + (ctx.lineWidth % 2) / 2
    ctx.moveTo(0, y)
    ctx.lineTo(view.width, y)
  }
  ctx.stroke()
  ctx.setLineDash([])
}

/** The bar numbers on screen that output `k` has a value for, one extra on both sides. */
function span(d: Drawn, view: View, k: number): { offset: number; from: number; to: number } {
  const offset = d.extras.offsets[k] ?? 0
  return {
    offset,
    from: Math.max(offset, Math.floor(view.from) - 1),
    to: Math.min(d.n - 1 + offset, Math.ceil(view.to) + 1),
  }
}

function line(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, style: OutputStyle): void {
  const col = d.cols[k]!
  const { offset, from, to } = span(d, view, k)
  ctx.strokeStyle = style.color
  ctx.lineWidth = style.width * view.ratio
  ctx.beginPath()
  let down = false
  for (let i = from; i <= to; i++) {
    const v = col[i - offset]!
    if (Number.isNaN(v)) {
      down = false
      continue
    }
    if (down) ctx.lineTo(view.x(i), view.y(v))
    else {
      ctx.moveTo(view.x(i), view.y(v))
      // A value with nothing beside it still shows as a dot.
      ctx.lineTo(view.x(i) + 0.01, view.y(v))
    }
    down = true
  }
  ctx.stroke()
}

function steps(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, output: Output, style: OutputStyle): void {
  const col = d.cols[k]!
  const { offset, from, to } = span(d, view, k)
  const half = view.spacing / 2
  ctx.strokeStyle = style.color
  ctx.lineWidth = Math.max(1, Math.round(style.width * view.ratio))
  ctx.beginPath()
  let start = from
  for (let i = from; i <= to; i++) {
    const v = col[i - offset]!
    if (i < to && col[i + 1 - offset] === v) continue
    if (!Number.isNaN(v)) {
      const y = Math.round(view.y(v)) + (ctx.lineWidth % 2) / 2
      ctx.moveTo(view.x(start) - half, y)
      ctx.lineTo(view.x(i) + half, y)
      // The newest level carries its name, so that eleven lines can be told apart.
      if (i === d.n - 1 + offset) {
        ctx.fillStyle = style.color
        ctx.font = `${11 * view.ratio}px 'Atkinson Hyperlegible Next Variable', sans-serif`
        ctx.textBaseline = 'middle'
        ctx.fillText(output.name, view.x(i) + half + 4 * view.ratio, y)
      }
    }
    start = i + 1
  }
  ctx.stroke()
}

function dots(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, style: OutputStyle): void {
  const col = d.cols[k]!
  const { offset, from, to } = span(d, view, k)
  const radius = Math.max(0.8, Math.min(2.4, (view.spacing / view.ratio) * 0.22)) * view.ratio * (style.width / 1.5)
  ctx.fillStyle = style.color
  ctx.beginPath()
  for (let i = from; i <= to; i++) {
    const v = col[i - offset]!
    if (Number.isNaN(v)) continue
    const x = view.x(i)
    const y = view.y(v)
    ctx.moveTo(x + radius, y)
    ctx.arc(x, y, radius, 0, 2 * Math.PI)
  }
  ctx.fill()
}

function histogram(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, output: Output, style: OutputStyle): void {
  const col = d.cols[k]!
  const { offset, from, to } = span(d, view, k)
  const wide = Math.max(1, Math.floor(view.spacing * 0.72))
  const zero = Math.round(view.y(0))
  for (let i = from; i <= to; i++) {
    const v = col[i - offset]!
    if (Number.isNaN(v)) continue
    const before = i > offset ? col[i - 1 - offset]! : NaN
    let up = true
    let alpha = 1
    if (output.coloring === 'candle') {
      const bar = d.bars[i - offset]
      up = !bar || bar[4] >= bar[1]
      alpha = 0.55
    } else if (output.coloring === 'change') up = !(v < before)
    else if (output.coloring === 'sign') {
      up = v >= 0
      if (Math.abs(v) < Math.abs(before) && v >= 0 === before >= 0) alpha = 0.45
    }
    ctx.globalAlpha = alpha
    ctx.fillStyle = up ? style.color : style.down
    const y = Math.round(view.y(v))
    const x = Math.round(view.x(i) - wide / 2)
    ctx.fillRect(x, Math.min(y, zero), wide, Math.max(1, Math.abs(y - zero)))
  }
  ctx.globalAlpha = 1
}

function segment(ctx: CanvasRenderingContext2D, d: Drawn, view: View, output: Output, style: OutputStyle): void {
  ctx.strokeStyle = style.color
  ctx.lineWidth = style.width * view.ratio
  ctx.beginPath()
  for (const s of d.extras.segments) {
    if (s.output !== output.id) continue
    ctx.moveTo(view.x(d.n - 1 - s.bars_back), view.y(s.from))
    ctx.lineTo(view.x(d.n - 1), view.y(s.to))
  }
  ctx.stroke()
}

export const withAlpha = (hex: string, alpha: number): string =>
  hex +
  Math.round(alpha * 255)
    .toString(16)
    .padStart(2, '0')

function paintFill(ctx: CanvasRenderingContext2D, d: Drawn, view: View, fill: Fill): void {
  const { outputs } = d.meta
  const a = outputs.findIndex((o) => o.id === fill.a)
  const b = outputs.findIndex((o) => o.id === fill.b)
  if (a < 0 || b < 0 || d.styles[a]!.off || d.styles[b]!.off) return
  const above = withAlpha(d.styles[a]!.color, FAINT)
  const below = withAlpha(fill.color === fill.color_down ? d.styles[a]!.color : d.styles[b]!.color, FAINT)
  if (outputs[a]!.plot === 'segment') {
    const top = d.extras.segments.find((s) => s.output === fill.a)
    const low = d.extras.segments.find((s) => s.output === fill.b)
    if (!top || !low) return
    ctx.fillStyle = above
    ctx.beginPath()
    ctx.moveTo(view.x(d.n - 1 - top.bars_back), view.y(top.from))
    ctx.lineTo(view.x(d.n - 1), view.y(top.to))
    ctx.lineTo(view.x(d.n - 1), view.y(low.to))
    ctx.lineTo(view.x(d.n - 1 - low.bars_back), view.y(low.from))
    ctx.fill()
    return
  }
  const { offset, from, to } = span(d, view, a)
  const A = d.cols[a]!
  const B = d.cols[b]!
  // Points of the current patch: along the first line, then back along the second one.
  let top: number[] = []
  let low: number[] = []
  let side = true
  const close = () => {
    if (top.length >= 4) {
      ctx.fillStyle = side ? above : below
      ctx.beginPath()
      ctx.moveTo(top[0]!, top[1]!)
      for (let i = 2; i < top.length; i += 2) ctx.lineTo(top[i]!, top[i + 1]!)
      for (let i = low.length - 2; i >= 0; i -= 2) ctx.lineTo(low[i]!, low[i + 1]!)
      ctx.fill()
    }
    top = []
    low = []
  }
  for (let i = from; i <= to; i++) {
    const p = A[i - offset]!
    const q = B[i - offset]!
    if (Number.isNaN(p) || Number.isNaN(q)) {
      close()
      continue
    }
    const now = p >= q
    if (top.length && now !== side) {
      // The lines cross between two bars: both patches end in that point.
      const p0 = A[i - 1 - offset]!
      const q0 = B[i - 1 - offset]!
      const t = (p0 - q0) / (p0 - q0 - (p - q))
      const x = view.x(i - 1 + t)
      const y = view.y(p0 + (p - p0) * t)
      top.push(x, y)
      low.push(x, y)
      close()
      top.push(x, y)
      low.push(x, y)
    }
    side = now
    top.push(view.x(i), view.y(p))
    low.push(view.x(i), view.y(q))
  }
  close()
}

/** Lowest and highest value on screen, or null when nothing is drawn there. */
export function visibleRange(d: Drawn, from: number, to: number): [number, number] | null {
  let min = Infinity
  let max = -Infinity
  const take = (v: number) => {
    if (v < min) min = v
    if (v > max) max = v
  }
  d.meta.outputs.forEach((output, k) => {
    // Pivot levels can be far away; making room for them would flatten the candles.
    if (d.styles[k]!.off || output.plot === 'hidden' || output.plot === 'step') return
    if (output.plot === 'segment') {
      for (const s of d.extras.segments) if (s.output === output.id && to >= d.n - 1 - s.bars_back) take(s.from), take(s.to)
      return
    }
    const col = d.cols[k]!
    const offset = d.extras.offsets[k] ?? 0
    const end = Math.min(d.n - 1, Math.ceil(to) - offset)
    for (let i = Math.max(0, Math.floor(from) - offset); i <= end; i++) take(col[i]!)
    if (output.plot === 'histogram') take(0)
  })
  if (d.meta.pane === 'separate') for (const level of d.meta.levels) take(level.value)
  return min <= max ? [min, max] : null
}
