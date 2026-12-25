import { clipLine, type Box } from './geometry'
import type { Drawing, Kind, LineLook, Point, Px, Weight } from './types'

export const UP = '#7cc36a'
export const DOWN = '#e5657a'
export const LINEN = '#ece6ee'
export const GROUND = '#1b1820'

/** What a drawing is made of on screen. Painting and hit testing read the same shapes. */
export type Shape =
  | { t: 'line'; pts: readonly Px[]; color: string; width: number; look: LineLook; smooth?: boolean; alpha?: number }
  | { t: 'area'; pts: readonly Px[]; color: string; alpha: number }
  | {
      t: 'label'
      x: number
      y: number
      h: 'left' | 'center' | 'right'
      v: 'top' | 'middle' | 'bottom'
      lines: readonly string[]
      size: number
      color: string
      back?: string
      /** A dark edge around the letters, for text that lies over candles. */
      edge?: boolean
      /** Set by `measureLabel`. */
      box: Box
    }

export interface ShapeContext {
  readonly w: number
  readonly h: number
  readonly tf: number
  y(price: number): number
  price(value: number): string
  textWidth(text: string, size: number): number
  /** Position in bars of each point. */
  readonly bars: readonly number[]
}

export interface Tool {
  readonly kind: Kind
  readonly name: string
  /** Clicks needed to place it. */
  readonly clicks: 1 | 2 | 3 | 'free'
  /** How far it reaches sideways: only as far as its points, or possibly across the whole chart. */
  readonly wide: boolean
  shapes(d: Drawing, p: readonly Px[], c: ShapeContext): Shape[]
  handles(p: readonly Px[], c: ShapeContext): Px[]
  /** The points after handle `i` is dragged to `to`. */
  drag(points: readonly Point[], i: number, to: Point): Point[]
}

const PAD = 5
export const TEXT_SIZES: Record<Weight, number> = { 1: 12, 2: 14, 3: 18, 4: 24 }
const LINE_HEIGHT = 1.3

type LabelInput = Omit<Extract<Shape, { t: 'label' }>, 't' | 'box'>
export function label(c: Pick<ShapeContext, 'textWidth'>, l: LabelInput): Shape {
  const pad = l.back ? PAD : 2
  const w = Math.max(...l.lines.map((s) => c.textWidth(s, l.size))) + pad * 2
  const h = l.lines.length * l.size * LINE_HEIGHT + pad * 2
  const x0 = l.h === 'left' ? l.x : l.h === 'right' ? l.x - w : l.x - w / 2
  const y0 = l.v === 'top' ? l.y : l.v === 'bottom' ? l.y - h : l.y - h / 2
  return { t: 'label', ...l, box: { x0, y0, x1: x0 + w, y1: y0 + h } }
}
export const labelPad = (l: { back?: string }): number => (l.back ? PAD : 2)
export const lineHeight = (size: number): number => size * LINE_HEIGHT

const line = (d: Drawing, ...pts: Px[]): Shape => ({
  t: 'line',
  pts,
  color: d.style.color,
  width: d.style.width,
  look: d.style.line,
})
const thin = (color: string, look: LineLook, alpha: number, ...pts: Px[]): Shape => ({
  t: 'line',
  pts,
  color,
  width: 1,
  look,
  alpha,
})
const area = (color: string, alpha: number, ...pts: Px[]): Shape => ({ t: 'area', pts, color, alpha })
const box = (x0: number, y0: number, x1: number, y1: number): [Px, Px, Px, Px] => [
  { x: x0, y: y0 },
  { x: x1, y: y0 },
  { x: x1, y: y1 },
  { x: x0, y: y1 },
]

const replace = (points: readonly Point[], i: number, to: Point): Point[] => points.map((p, j) => (j === i ? to : p))
const asPoints = (p: readonly Px[]): Px[] => [...p]

function straight(kind: Kind, name: string, back: boolean, ahead: boolean): Tool {
  return {
    kind,
    name,
    clicks: 2,
    wide: back || ahead,
    shapes(d, p, c) {
      const [a, b] = p as [Px, Px]
      // Clipping keeps dash patterns and huge coordinates out of the canvas.
      const cut = clipLine(a, b, { x0: -20, y0: -20, x1: c.w + 20, y1: c.h + 20 }, back, ahead)
      return cut ? [line(d, ...cut)] : []
    },
    handles: asPoints,
    drag: replace,
  }
}

export const FIB_LEVELS = [0, 0.236, 0.382, 0.5, 0.618, 0.786, 1, 1.618] as const
export const FIB_EXTENSION_LEVELS = [0, 0.382, 0.618, 1, 1.272, 1.618, 2, 2.618] as const

/** The colour of new drawings until one is chosen. */
export const FIRST_COLOR = '#3790c9'
export const ASH = '#a89fb1'
/**
 * Each level in a colour of its own, in the order of the rainbow: rose at the start, pink at the far end. Both tools
 * have eight levels, so a level has the same colour in either. Every colour is one of the palette's, so each one
 * can be seen on the dark ground.
 */
export const RAINBOW_LEVELS: readonly string[] = [
  '#e5657a', // rose, red
  '#c47901', // clay, orange
  '#e8b84a', // honey, yellow
  '#7cc36a', // leaf, green
  '#49d6f6', // teal, cyan
  '#3790c9', // sky, blue
  '#b095ff', // plum, violet
  '#ffa3c1', // pink
]
const RAINBOW = `conic-gradient(${[...RAINBOW_LEVELS, RAINBOW_LEVELS[0]].join(', ')})`
/** Whether a drawing shows each of its levels in a colour of its own. */
export const manyColors = (d: Pick<Drawing, 'kind' | 'style'>): boolean => (d.kind === 'fib' || d.kind === 'fibext') && d.style.many === true
/** What a small square shows for the colour of a drawing, as a CSS background. */
export const swatchOf = (d: Pick<Drawing, 'kind' | 'style'>): string => (manyColors(d) ? RAINBOW : d.style.color)
/** The same for the choice of many colours itself. */
export const MANY_SWATCH = RAINBOW

function levels(d: Drawing, c: ShapeContext, x0: number, x1: number, at: (r: number) => number, ratios: readonly number[]) {
  const out: Shape[] = []
  const many = manyColors(d)
  let before: number | null = null
  ratios.forEach((r, i) => {
    const price = at(r)
    const y = c.y(price)
    const color = many ? (RAINBOW_LEVELS[i] ?? ASH) : d.style.color
    // Faint, or the candles under eight bands are hard to read. With a colour on every line the bands stay grey.
    if (before !== null) out.push(area(many ? ASH : color, i % 2 ? 0.07 : 0.035, ...box(x0, before, x1, y)))
    before = y
    out.push({ ...line(d, { x: x0, y }, { x: x1, y }), color })
    // At the right end, where the names of the indicators are not. Inside the edge of the chart, so that a
    // level that ends off screen still says what it is.
    const x = Math.min(c.w - 4, x1 - 2)
    if (x > x0)
      out.push(
        label(c, { x, y: y - 1, h: 'right', v: 'bottom', lines: [`${r}  ${c.price(price)}`], size: 11, color, edge: true }),
      )
  })
  return out
}
/** The line from point to point of a Fibonacci tool. */
const guide = (d: Drawing): string => (manyColors(d) ? ASH : d.style.color)

/** Long and short. Points: entry, target, stop. The target and stop share the right edge's time. */
function position(kind: 'long' | 'short', name: string): Tool {
  const side = kind === 'long' ? 1 : -1
  const above = (a: number, b: number) => (side > 0 ? Math.max(a, b) : Math.min(a, b))
  const below = (a: number, b: number) => (side > 0 ? Math.min(a, b) : Math.max(a, b))
  return {
    kind,
    name,
    clicks: 1,
    wide: false,
    shapes(d, p, c) {
      const [entry, target, stop] = d.points as [Point, Point, Point]
      const [e, t, s] = p as [Px, Px, Px]
      const x0 = Math.min(e.x, t.x)
      const x1 = Math.max(e.x, t.x)
      const gain = Math.abs(target.price - entry.price)
      const risk = Math.abs(entry.price - stop.price)
      const part = (n: number) => (entry.price ? ` (${((n / Math.abs(entry.price)) * 100).toFixed(2)}%)` : '')
      const mid = (x0 + x1) / 2
      const out: Shape[] = [
        area(UP, 0.18, ...box(x0, e.y, x1, t.y)),
        area(DOWN, 0.18, ...box(x0, e.y, x1, s.y)),
        { t: 'line', pts: [{ x: x0, y: t.y }, { x: x1, y: t.y }], color: UP, width: 1, look: 'solid' },
        { t: 'line', pts: [{ x: x0, y: s.y }, { x: x1, y: s.y }], color: DOWN, width: 1, look: 'solid' },
        line(d, { x: x0, y: e.y }, { x: x1, y: e.y }),
      ]
      if (mid < -200 || mid > c.w + 200) return out
      const say = (y: number, v: 'top' | 'bottom' | 'middle', text: string, back: string) =>
        out.push(label(c, { x: mid, y, h: 'center', v, lines: [text], size: 11, color: GROUND, back }))
      // Outside the boxes, which change places on a flipped chart.
      say(t.y, t.y <= e.y ? 'bottom' : 'top', `Target ${c.price(target.price)}${part(gain)}`, UP)
      say(s.y, s.y >= e.y ? 'top' : 'bottom', `Stop ${c.price(stop.price)}${part(risk)}`, DOWN)
      say(e.y, 'middle', `Entry ${c.price(entry.price)}  R:R ${risk > 0 ? (gain / risk).toFixed(2) : '–'}`, LINEN)
      return out
    },
    handles(p) {
      const [e, t, s] = p as [Px, Px, Px]
      return [e, { x: e.x, y: t.y }, { x: e.x, y: s.y }, { x: t.x, y: e.y }]
    },
    drag(points, i, to) {
      const [entry, target, stop] = points as [Point, Point, Point]
      // The entry stays between target and stop, otherwise the ratio means nothing.
      if (i === 0)
        return [{ time: to.time, price: above(below(to.price, target.price), stop.price) }, target, stop]
      if (i === 1) return [entry, { ...target, price: above(to.price, entry.price) }, stop]
      if (i === 2) return [entry, target, { ...stop, price: below(to.price, entry.price) }]
      return [entry, { ...target, time: to.time }, { ...stop, time: to.time }]
    },
  }
}

export function formatSpan(seconds: number): string {
  const s = Math.abs(Math.round(seconds))
  const d = Math.floor(s / 86400)
  const h = Math.floor((s % 86400) / 3600)
  const m = Math.floor((s % 3600) / 60)
  const parts = [d && `${d}d`, h && `${h}h`, m && `${m}m`].filter(Boolean)
  return parts.slice(0, 2).join(' ') || '0m'
}

const corners = (p: readonly Px[]): Px[] => {
  const [a, b] = p as [Px, Px]
  return [a, b, { x: b.x, y: a.y }, { x: a.x, y: b.y }]
}
function dragCorner(points: readonly Point[], i: number, to: Point): Point[] {
  const [a, b] = points as [Point, Point]
  if (i === 0) return [to, b]
  if (i === 1) return [a, to]
  if (i === 2) return [{ ...a, price: to.price }, { ...b, time: to.time }]
  return [{ ...a, time: to.time }, { ...b, price: to.price }]
}

const HEAD = 10
function arrowHead(a: Px, b: Px, size: number): Px[] {
  const angle = Math.atan2(b.y - a.y, b.x - a.x)
  const wing = (turn: number): Px => ({ x: b.x - size * Math.cos(angle + turn), y: b.y - size * Math.sin(angle + turn) })
  return [wing(0.5), b, wing(-0.5)]
}

const LIST: Tool[] = [
  straight('trend', 'Trend line', false, false),
  straight('ray', 'Ray', false, true),
  straight('extended', 'Extended line', true, true),
  {
    kind: 'hline',
    name: 'Horizontal line',
    clicks: 1,
    wide: true,
    shapes: (d, [p], c) => [line(d, { x: 0, y: p!.y }, { x: c.w, y: p!.y })],
    handles: ([p], c) => [{ x: c.w / 2, y: p!.y }],
    drag: ([p], _i, to) => [{ time: p!.time, price: to.price }],
  },
  {
    kind: 'hray',
    name: 'Horizontal ray',
    clicks: 1,
    wide: true,
    shapes: (d, [p], c) => (p!.x > c.w ? [] : [line(d, { x: Math.max(-20, p!.x), y: p!.y }, { x: c.w, y: p!.y })]),
    handles: asPoints,
    drag: replace,
  },
  {
    kind: 'vline',
    name: 'Vertical line',
    clicks: 1,
    wide: false,
    shapes: (d, [p], c) => [line(d, { x: p!.x, y: 0 }, { x: p!.x, y: c.h })],
    handles: ([p], c) => [{ x: p!.x, y: c.h / 2 }],
    drag: ([p], _i, to) => [{ time: to.time, price: p!.price }],
  },
  {
    kind: 'channel',
    name: 'Parallel channel',
    clicks: 3,
    wide: false,
    shapes(d, p) {
      const [a, b, o] = p as [Px, Px, Px?]
      if (!o) return [line(d, a, b)]
      // The second line passes through the third point.
      const steep = a.x === b.x
      const dx = steep ? o.x - a.x : 0
      const dy = steep ? 0 : o.y - (a.y + ((b.y - a.y) * (o.x - a.x)) / (b.x - a.x))
      const at = (q: Px, k: number): Px => ({ x: q.x + dx * k, y: q.y + dy * k })
      return [
        area(d.style.color, 0.1, a, b, at(b, 1), at(a, 1)),
        thin(d.style.color, 'dashed', 0.6, at(a, 0.5), at(b, 0.5)),
        line(d, a, b),
        line(d, at(a, 1), at(b, 1)),
      ]
    },
    handles: asPoints,
    drag: replace,
  },
  {
    kind: 'rect',
    name: 'Rectangle',
    clicks: 2,
    wide: false,
    shapes(d, p) {
      const [a, b] = p as [Px, Px]
      const edge = box(a.x, a.y, b.x, b.y)
      return [area(d.style.color, 0.12, ...edge), line(d, ...edge, edge[0])]
    },
    handles: corners,
    drag: dragCorner,
  },
  {
    kind: 'fib',
    name: 'Fib retracement',
    clicks: 2,
    wide: false,
    shapes(d, p, c) {
      const [a, b] = p as [Px, Px]
      const [from, to] = d.points as [Point, Point]
      return [
        ...levels(d, c, Math.min(a.x, b.x), Math.max(a.x, b.x), (r) => to.price + (from.price - to.price) * r, FIB_LEVELS),
        thin(guide(d), 'dashed', 0.6, a, b),
      ]
    },
    handles: asPoints,
    drag: replace,
  },
  {
    kind: 'fibext',
    name: 'Fib extension',
    clicks: 3,
    wide: false,
    shapes(d, p, c) {
      const [a, b, o] = p as [Px, Px, Px?]
      if (!o) return [line(d, a, b)]
      const [from, to, base] = d.points as [Point, Point, Point]
      const x0 = Math.min(b.x, o.x)
      const x1 = Math.max(b.x, o.x)
      return [
        ...levels(d, c, x0, x1, (r) => base.price + (to.price - from.price) * r, FIB_EXTENSION_LEVELS),
        thin(guide(d), 'dashed', 0.6, a, b, o),
      ]
    },
    handles: asPoints,
    drag: replace,
  },
  position('long', 'Long position'),
  position('short', 'Short position'),
  {
    kind: 'measure',
    name: 'Measure',
    clicks: 2,
    wide: false,
    shapes(d, p, c) {
      const [a, b] = p as [Px, Px]
      const [from, to] = d.points as [Point, Point]
      const diff = to.price - from.price
      const sign = diff > 0 ? '+' : diff < 0 ? '−' : ''
      const percent = from.price ? ` (${sign}${Math.abs((diff / from.price) * 100).toFixed(2)}%)` : ''
      const bars = Math.round((c.bars[1] ?? 0) - (c.bars[0] ?? 0))
      const mid = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }
      const up = b.y <= a.y
      const across: Px = { x: b.x, y: mid.y }
      const down: Px = { x: mid.x, y: b.y }
      return [
        area(d.style.color, 0.14, ...box(a.x, a.y, b.x, b.y)),
        line(d, { x: a.x, y: mid.y }, across),
        line(d, { x: mid.x, y: a.y }, down),
        ...(Math.abs(b.x - a.x) > 8 ? [{ ...line(d, ...arrowHead({ x: a.x, y: mid.y }, across, 6)), look: 'solid' } as Shape] : []),
        ...(Math.abs(b.y - a.y) > 8 ? [{ ...line(d, ...arrowHead({ x: mid.x, y: a.y }, down, 6)), look: 'solid' } as Shape] : []),
        label(c, {
          x: mid.x,
          y: b.y + (up ? -6 : 6),
          h: 'center',
          v: up ? 'bottom' : 'top',
          lines: [
            `${sign}${c.price(Math.abs(diff))}${percent}`,
            `${bars} ${Math.abs(bars) === 1 ? 'bar' : 'bars'}, ${formatSpan(to.time - from.time)}`,
          ],
          size: 12,
          color: GROUND,
          back: d.style.color,
        }),
      ]
    },
    handles: corners,
    drag: dragCorner,
  },
  {
    kind: 'text',
    name: 'Text',
    clicks: 1,
    wide: true,
    shapes: (d, [p], c) => [
      label(c, {
        x: p!.x,
        y: p!.y,
        h: 'left',
        v: 'middle',
        lines: (d.text.trim() ? d.text : 'Text').split('\n'),
        size: TEXT_SIZES[d.style.width],
        color: d.style.color,
      }),
    ],
    // The text itself is the thing to grab.
    handles: () => [],
    drag: replace,
  },
  {
    kind: 'arrow',
    name: 'Arrow',
    clicks: 2,
    wide: false,
    shapes(d, p) {
      const [a, b] = p as [Px, Px]
      return [line(d, a, b), { ...line(d, ...arrowHead(a, b, HEAD + d.style.width * 2)), look: 'solid' } as Shape]
    },
    handles: asPoints,
    drag: replace,
  },
  {
    kind: 'brush',
    name: 'Brush',
    clicks: 'free',
    wide: false,
    shapes: (d, p) => [{ ...line(d, ...p), smooth: true } as Shape],
    handles: () => [],
    drag: replace,
  },
]

export const TOOLS = Object.fromEntries(LIST.map((t) => [t.kind, t])) as unknown as Record<Kind, Tool>
