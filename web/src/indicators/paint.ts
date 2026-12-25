import type { BarTuple } from '../lib/types'
import { css, font, seen, weaker } from './ink'
import { marks, type Stack } from './marks'
import { paintShapes, paintTables, shapeRange } from './shapes'
import type { Dash, Extras, Fill, Mark, Meta, Output, Plot } from './types'

/** How an output looks: as it was made, as the run found out, and as the person wants it. */
export interface OutputStyle {
  plot: Plot
  color: string
  down: string
  /** The person chose the color, so it counts for every bar. */
  own: boolean
  width: number
  off: boolean
  /** The person hid it. What a script hides itself can still have a filled area next to it. */
  gone: boolean
  dash: Dash
  base: number
  mark: Mark | null
  /** Only so many of the newest bars; 0 is all of them. */
  last: number
}

export interface Drawn {
  meta: Meta
  /** Where an output is in `cols` and `styles`. */
  at: ReadonlyMap<string, number>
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
  /** The pane's scale is upside down, so signs and labels turn over with it. */
  flip: boolean
  /** Whether an output belongs to the pane that is drawn. */
  here: (main: boolean) => boolean
  /** How far a table of this height stays from the edge at `place`, such as 'top_right'. */
  table: (place: string, height: number) => number
}

const FAINT = 0.09
const isScript = (d: Drawn) => d.meta.group === 'script'

/** Everything behind the candles. */
export function paintGround(ctx: CanvasRenderingContext2D, d: Drawn, view: View): void {
  d.meta.outputs.forEach((o, k) => {
    if (o.plot === 'background' && !d.styles[k]!.off && view.here(o.main)) ground(ctx, d, view, k)
  })
  for (const fill of d.meta.fills) {
    const a = d.at.get(fill.a)
    if (a !== undefined && view.here(d.meta.outputs[a]!.main)) paintFill(ctx, d, view, fill)
  }
}

export function paintLines(ctx: CanvasRenderingContext2D, d: Drawn, view: View): void {
  if (view.here(false)) paintLevels(ctx, d.meta, view)
  ctx.lineJoin = 'round'
  ctx.lineCap = 'butt'
  const stack: Stack = new Map()
  d.meta.outputs.forEach((output, k) => {
    const style = d.styles[k]!
    if (style.off || !view.here(output.main)) return
    switch (style.plot) {
      case 'line':
      case 'breaks':
        return line(ctx, d, view, k, style)
      case 'step':
        return isScript(d) ? stairs(ctx, d, view, k, style) : steps(ctx, d, view, k, output, style)
      case 'area':
        area(ctx, d, view, k, style)
        return line(ctx, d, view, k, style)
      case 'dots':
      case 'crosses':
        return dots(ctx, d, view, k, style)
      case 'histogram':
      case 'columns':
        return histogram(ctx, d, view, k, output, style)
      case 'segment':
        return segment(ctx, d, view, output, style)
      case 'level':
        return level(ctx, d, view, k, style)
      case 'ohlc':
        return candles(ctx, d, view, k, output, style)
      case 'mark':
        return marks(ctx, d, view, k, style, stack)
    }
  })
  ctx.globalAlpha = 1
  ctx.setLineDash([])
  paintShapes(ctx, d, view)
}

/** What stands still while the chart moves. */
export function paintTop(ctx: CanvasRenderingContext2D, d: Drawn, view: View): void {
  paintTables(ctx, d, view)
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
export function span(d: Drawn, view: View, k: number, last = 0): { offset: number; from: number; to: number } {
  const offset = d.extras.offsets[k] ?? 0
  return {
    offset,
    from: Math.max(offset, Math.floor(view.from) - 1, last ? d.n - last + offset : 0),
    to: Math.min(d.n - 1 + offset, Math.ceil(view.to) + 1),
  }
}

/** The color of an output at each bar; null where it is invisible. */
export function colorAt(d: Drawn, k: number): (j: number) => string | null {
  const style = d.styles[k]!
  const output = d.meta.outputs[k]!
  const tint = !style.own && output.tint ? d.cols[d.at.get(output.tint)!] : undefined
  if (tint) return (j) => seen(tint[j]!)
  const by = output.by ? d.cols[d.at.get(output.by)!] : undefined
  if (by) return (j) => (by[j]! < 0 ? style.down : style.color)
  const color = style.color.endsWith('00') && style.color.length > 7 ? null : style.color
  return () => color
}

export function dash(ctx: CanvasRenderingContext2D, kind: Dash, width: number, ratio: number): void {
  const unit = Math.max(1, width) * ratio
  ctx.setLineDash(kind === 'dashed' ? [4 * unit, 3 * unit] : kind === 'dotted' ? [unit, 2 * unit] : [])
}

function line(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, style: OutputStyle): void {
  const col = d.cols[k]!
  const color = colorAt(d, k)
  let { offset, from, to } = span(d, view, k, style.last)
  // Lines of scripts pass over bars without a value, unless their style says otherwise.
  const bridges = isScript(d) && style.plot === 'line'
  if (bridges) {
    const least = style.last ? from : offset
    while (from > least && Number.isNaN(col[from - offset]!)) from--
    const most = d.n - 1 + offset
    while (to < most && Number.isNaN(col[to - offset]!)) to++
  }
  ctx.lineWidth = style.width * view.ratio
  dash(ctx, style.dash, style.width, view.ratio)
  let [x0, y0] = [NaN, NaN]
  let used: string | null = null
  const end = () => {
    if (used) ctx.stroke()
    used = null
  }
  for (let i = from; i <= to; i++) {
    const v = col[i - offset]!
    if (Number.isNaN(v)) {
      if (!bridges) x0 = NaN
      continue
    }
    const x = view.x(i)
    const y = view.y(v)
    const now = color(i - offset)
    if (now !== used) {
      end()
      if (now) {
        used = ctx.strokeStyle = now
        ctx.beginPath()
        if (!Number.isNaN(x0)) ctx.moveTo(x0, y0)
      }
    }
    if (used) {
      if (Number.isNaN(x0)) {
        ctx.moveTo(x, y)
        // A value with nothing beside it still shows as a dot.
        ctx.lineTo(x + 0.01, y)
      } else ctx.lineTo(x, y)
    }
    ;[x0, y0] = [x, y]
  }
  end()
  ctx.setLineDash([])
}

/** Named levels per period: pivots. */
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
        ctx.font = font(11 * view.ratio)
        ctx.textAlign = 'left'
        ctx.textBaseline = 'middle'
        ctx.fillText(output.name, view.x(i) + half + 4 * view.ratio, y)
      }
    }
    start = i + 1
  }
  ctx.stroke()
}

/** The step line of a script: level over each bar, upright between them. */
function stairs(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, style: OutputStyle): void {
  const col = d.cols[k]!
  const color = colorAt(d, k)
  const { offset, from, to } = span(d, view, k, style.last)
  const half = view.spacing / 2
  ctx.lineWidth = style.width * view.ratio
  dash(ctx, style.dash, style.width, view.ratio)
  let before = NaN
  for (let i = from; i <= to; i++) {
    const v = col[i - offset]!
    const now = Number.isNaN(v) ? null : color(i - offset)
    if (!now) {
      before = NaN
      continue
    }
    const [x, y] = [view.x(i) - half, view.y(v)]
    ctx.strokeStyle = now
    ctx.beginPath()
    if (Number.isNaN(before)) ctx.moveTo(x, y)
    else {
      ctx.moveTo(x, before)
      ctx.lineTo(x, y)
    }
    // Bars of one height and color make one stroke.
    while (i < to && col[i + 1 - offset] === v && color(i + 1 - offset) === now) i++
    ctx.lineTo(view.x(i) + half, y)
    ctx.stroke()
    before = y
  }
  ctx.setLineDash([])
}

function area(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, style: OutputStyle): void {
  const col = d.cols[k]!
  const color = colorAt(d, k)
  const { offset, from, to } = span(d, view, k, style.last)
  const base = view.y(style.base)
  let used: string | null = null
  let first = 0
  let last = 0
  const end = () => {
    if (!used) return
    ctx.lineTo(last, base)
    ctx.lineTo(first, base)
    ctx.fillStyle = weaker(used, 0.35)
    ctx.fill()
    used = null
  }
  for (let i = from; i <= to; i++) {
    const v = col[i - offset]!
    const now = Number.isNaN(v) ? null : color(i - offset)
    const x = view.x(i)
    if (now !== used) {
      const joined = used && now
      if (joined) {
        ctx.lineTo(x, view.y(v))
        last = x
      }
      end()
      if (now) {
        used = now
        first = x
        ctx.beginPath()
        ctx.moveTo(x, view.y(v))
      }
    } else if (used) ctx.lineTo(x, view.y(v))
    last = x
  }
  end()
}

function dots(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, style: OutputStyle): void {
  const col = d.cols[k]!
  const color = colorAt(d, k)
  const { offset, from, to } = span(d, view, k, style.last)
  const room = Math.max(0.8, Math.min(2.4, (view.spacing / view.ratio) * 0.22))
  const radius = (isScript(d) ? 0.9 + style.width * 0.6 : room * (style.width / 1.5)) * view.ratio
  const cross = style.plot === 'crosses'
  ctx.lineWidth = Math.max(1, view.ratio)
  let used: string | null = null
  const end = () => {
    if (used) cross ? ctx.stroke() : ctx.fill()
  }
  for (let i = from; i <= to; i++) {
    const v = col[i - offset]!
    if (Number.isNaN(v)) continue
    const now = color(i - offset)
    if (!now) continue
    if (now !== used) {
      end()
      used = ctx.fillStyle = ctx.strokeStyle = now
      ctx.beginPath()
    }
    const x = view.x(i)
    const y = view.y(v)
    if (cross) {
      const r = radius * 1.5
      ctx.moveTo(x - r, y)
      ctx.lineTo(x + r, y)
      ctx.moveTo(x, y - r)
      ctx.lineTo(x, y + r)
    } else {
      ctx.moveTo(x + radius, y)
      ctx.arc(x, y, radius, 0, 2 * Math.PI)
    }
  }
  end()
}

function histogram(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, output: Output, style: OutputStyle): void {
  const col = d.cols[k]!
  const color = colorAt(d, k)
  const { offset, from, to } = span(d, view, k, style.last)
  const full = Math.max(1, Math.floor(view.spacing * 0.72))
  // The histogram of a script is a row of sticks, as thick as the script says.
  const wide = isScript(d) && style.plot === 'histogram' ? Math.max(1, Math.min(full, Math.round(style.width * view.ratio))) : full
  const zero = Math.round(view.y(style.base))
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
    const paint = up ? color(i - offset) : style.down
    if (!paint) continue
    ctx.globalAlpha = alpha
    ctx.fillStyle = paint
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

/** One height across the whole pane. */
function level(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, style: OutputStyle): void {
  const v = d.cols[k]![d.n - 1]!
  const color = colorAt(d, k)(d.n - 1)
  if (Number.isNaN(v) || !color) return
  ctx.strokeStyle = color
  ctx.lineWidth = Math.max(1, Math.round(style.width * view.ratio))
  dash(ctx, style.dash, style.width, view.ratio)
  const y = Math.round(view.y(v)) + (ctx.lineWidth % 2) / 2
  ctx.beginPath()
  ctx.moveTo(0, y)
  ctx.lineTo(view.width, y)
  ctx.stroke()
  ctx.setLineDash([])
}

function candles(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number, output: Output, style: OutputStyle): void {
  if (!output.candle) return
  const [open, high, low] = output.candle.map((id) => d.cols[d.at.get(id)!]!) as [Float64Array, Float64Array, Float64Array]
  const close = d.cols[k]!
  const color = colorAt(d, k)
  const { from, to } = span(d, view, k, style.last)
  const wide = Math.max(1, Math.floor(view.spacing * 0.72))
  const thin = Math.max(1, Math.floor(view.ratio))
  for (let i = from; i <= to; i++) {
    const paint = Number.isNaN(close[i]!) ? null : color(i)
    if (!paint) continue
    ctx.fillStyle = paint
    const x = view.x(i)
    const [o, h, l, c] = [open[i]!, high[i]!, low[i]!, close[i]!].map((v) => Math.round(view.y(v))) as [number, number, number, number]
    ctx.fillRect(Math.round(x - thin / 2), Math.min(h, l), thin, Math.max(1, Math.abs(l - h)))
    if (wide > thin) ctx.fillRect(Math.round(x - wide / 2), Math.min(o, c), wide, Math.max(1, Math.abs(c - o)))
  }
}

/** Bands from top to bottom, one color per bar. */
function ground(ctx: CanvasRenderingContext2D, d: Drawn, view: View, k: number): void {
  const col = d.cols[k]!
  const { offset, from, to } = span(d, view, k)
  const half = view.spacing / 2
  const own = d.styles[k]!.own ? weaker(d.styles[k]!.color, 0.15) : null
  for (let i = from; i <= to; i++) {
    const packed = col[i - offset]!
    const color = seen(packed)
    if (!color) continue
    const start = i
    while (i < to && col[i + 1 - offset] === packed) i++
    const left = Math.round(view.x(start) - half)
    ctx.fillStyle = own ?? color
    ctx.fillRect(left, 0, Math.round(view.x(i) + half) - left, view.height)
  }
}

function paintFill(ctx: CanvasRenderingContext2D, d: Drawn, view: View, fill: Fill): void {
  const { outputs } = d.meta
  const a = d.at.get(fill.a)
  const b = d.at.get(fill.b)
  if (a === undefined || b === undefined || d.styles[a]!.gone || d.styles[b]!.gone) return
  const script = isScript(d)
  const above = script ? fill.color : weaker(d.styles[a]!.color, FAINT)
  const below = script ? fill.color_down : weaker(fill.color === fill.color_down ? d.styles[a]!.color : d.styles[b]!.color, FAINT)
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
  const A = d.cols[a]!
  const B = d.cols[b]!
  if (outputs[a]!.plot === 'level' && outputs[b]!.plot === 'level' && !fill.tint && !fill.gradient) {
    const [p, q] = [view.y(A[d.n - 1]!), view.y(B[d.n - 1]!)]
    if (Number.isNaN(p + q)) return
    ctx.fillStyle = above
    ctx.fillRect(0, Math.min(p, q), view.width, Math.abs(p - q))
    return
  }
  const { offset, from, to } = span(d, view, a, d.styles[a]!.last)
  if (fill.gradient) {
    gradient(ctx, d, view, fill.gradient, A, B, { offset, from, to })
    return
  }
  const tint = fill.tint ? d.cols[d.at.get(fill.tint)!] : undefined
  // Points of the current patch: along the first line, then back along the second one.
  let top: number[] = []
  let low: number[] = []
  let side = true
  let color: string | null = null
  const close = () => {
    if (top.length >= 4 && color) {
      ctx.fillStyle = color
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
    const next = tint ? seen(tint[i - offset]!) : now ? above : below
    const [x, py, qy] = [view.x(i), view.y(p), view.y(q)]
    if (top.length && tint && next !== color) {
      // The area between two bars has the color of the later one.
      const [x0, t0, l0] = [top.at(-2)!, top.at(-1)!, low.at(-1)!]
      close()
      top.push(x0, t0)
      low.push(x0, l0)
    } else if (top.length && !tint && now !== side && above !== below) {
      // The lines cross between two bars: both patches end in that point.
      const p0 = A[i - 1 - offset]!
      const q0 = B[i - 1 - offset]!
      const t = (p0 - q0) / (p0 - q0 - (p - q))
      const cx = view.x(i - 1 + t)
      const cy = view.y(p0 + (p - p0) * t)
      top.push(cx, cy)
      low.push(cx, cy)
      close()
      top.push(cx, cy)
      low.push(cx, cy)
    }
    side = now
    color = next
    top.push(x, py)
    low.push(x, qy)
  }
  close()
}

/** A fill whose color changes with the price, bar by bar. */
function gradient(
  ctx: CanvasRenderingContext2D,
  d: Drawn,
  view: View,
  ids: readonly string[],
  A: Float64Array,
  B: Float64Array,
  { offset, from, to }: { offset: number; from: number; to: number },
): void {
  const [high, low, highColor, lowColor] = ids.map((id) => d.cols[d.at.get(id)!]!) as [Float64Array, Float64Array, Float64Array, Float64Array]
  for (let i = from + 1; i <= to; i++) {
    const j = i - offset
    const [a0, b0, a1, b1] = [A[j - 1]!, B[j - 1]!, A[j]!, B[j]!]
    const [y1, y2] = [view.y(high[j]!), view.y(low[j]!)]
    if (Number.isNaN(a0 + b0 + a1 + b1) || !Number.isFinite(y1) || !Number.isFinite(y2) || y1 === y2) continue
    const paint = ctx.createLinearGradient(0, y1, 0, y2)
    paint.addColorStop(0, Number.isNaN(highColor[j]!) ? '#00000000' : css(highColor[j]!))
    paint.addColorStop(1, Number.isNaN(lowColor[j]!) ? '#00000000' : css(lowColor[j]!))
    ctx.fillStyle = paint
    ctx.beginPath()
    const [x0, x1] = [view.x(i - 1), view.x(i) + 0.5]
    ctx.moveTo(x0, view.y(a0))
    ctx.lineTo(x1, view.y(a1))
    ctx.lineTo(x1, view.y(b1))
    ctx.lineTo(x0, view.y(b0))
    ctx.fill()
  }
}

/**
 * Lowest and highest value on screen, or null when nothing is drawn there. `main` asks for what lies
 * over the candles; then values far away from the candles do not count, or they would flatten them.
 */
export function visibleRange(d: Drawn, from: number, to: number, main: boolean): [number, number] | null {
  let min = Infinity
  let max = -Infinity
  let [least, most] = [-Infinity, Infinity]
  if (main) {
    let [lo, hi] = [Infinity, -Infinity]
    for (let i = Math.max(0, Math.floor(from)); i <= Math.min(d.bars.length - 1, Math.ceil(to)); i++) {
      lo = Math.min(lo, d.bars[i]![3])
      hi = Math.max(hi, d.bars[i]![2])
    }
    if (lo <= hi) [least, most] = [lo - (hi - lo), hi + (hi - lo)]
  }
  const take = (v: number) => {
    if (v < least || v > most) return
    if (v < min) min = v
    if (v > max) max = v
  }
  const all = main && d.meta.pane === 'overlay'
  d.meta.outputs.forEach((output, k) => {
    const style = d.styles[k]!
    if (style.off || !(all || output.main === main)) return
    switch (style.plot) {
      case 'segment':
        for (const s of d.extras.segments) if (s.output === output.id && to >= d.n - 1 - s.bars_back) take(s.from), take(s.to)
        return
      case 'level':
        return take(d.cols[k]![d.n - 1]!)
      case 'mark':
        if (style.mark?.place !== 'value') return
        break
      // Pivot levels can be far away; making room for them would flatten the candles.
      case 'step':
        if (!isScript(d)) return
        break
      case 'hidden':
      case 'alert':
      case 'tint':
      case 'shape':
      case 'candles':
      case 'background':
        return
    }
    const offset = d.extras.offsets[k] ?? 0
    const end = Math.min(d.n - 1, Math.ceil(to) - offset)
    const start = Math.max(0, Math.floor(from) - offset, style.last ? d.n - style.last : 0)
    const cols = [d.cols[k]!, ...(style.plot === 'ohlc' ? (output.candle ?? []).map((id) => d.cols[d.at.get(id)!]!) : [])]
    for (const col of cols) for (let i = start; i <= end; i++) take(col[i]!)
    if (style.plot === 'histogram' || style.plot === 'columns' || style.plot === 'area') take(style.base)
  })
  if (!main) {
    for (const level of d.meta.levels) take(level.value)
    shapeRange(d, from, to, take)
  }
  return min <= max ? [min, max] : null
}
