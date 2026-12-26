/** Drawings that a script makes itself: lines, boxes, labels, paths, tables. */
import { css, font, onto, weaker } from './ink'
import { sign, turned } from './marks'
import { dash, type Drawn, type View } from './paint'
import type { Cell, Extend, Ink, Shape, Sign, Stroke, Words } from './types'

type Point = [number, number]
type Of<F extends Shape['form']> = Extract<Shape, { form: F }>

const shown = (d: Drawn, view: View, s: Shape): boolean => !d.styles[d.at.get(s.output)!]?.off && view.here(s.main)

export function paintShapes(ctx: CanvasRenderingContext2D, d: Drawn, view: View): void {
  if (!d.extras.shapes.length) return
  ctx.save()
  for (const s of d.extras.shapes) {
    if (s.form === 'table' || !shown(d, view, s)) continue
    const color = colorOf(d, s)
    if (s.form === 'line') line(ctx, view, s, color)
    else if (s.form === 'box') box(ctx, view, s, color)
    else if (s.form === 'label') label(ctx, d, view, s, color)
    else if (s.form === 'between') between(ctx, view, s, color)
    else path(ctx, view, s, color)
  }
  ctx.restore()
}

export function paintTables(ctx: CanvasRenderingContext2D, d: Drawn, view: View): void {
  for (const s of d.extras.shapes) if (s.form === 'table' && shown(d, view, s)) table(ctx, view, s, colorOf(d, s))
}

/** Calls `take` with every price that a drawing on screen reaches. */
export function shapeRange(d: Drawn, from: number, to: number, take: (v: number) => void): void {
  const both = (x1: number, x2: number, extend: Extend, ...ys: number[]) => {
    const [l, r] = [Math.min(x1, x2), Math.max(x1, x2)]
    if ((l <= to || extend === 'left' || extend === 'both') && (r >= from || extend === 'right' || extend === 'both')) ys.forEach(take)
  }
  for (const s of d.extras.shapes) {
    if (s.main || d.styles[d.at.get(s.output)!]?.off) continue
    if (s.form === 'line' || s.form === 'box') both(s.at[0], s.at[2], s.extend, s.at[1], s.at[3])
    else if (s.form === 'label' && s.place === 'value') both(s.x, s.x, 'none', s.y)
    else if (s.form === 'path') for (const [x, y] of s.points) both(x, x, 'none', y)
  }
}

const colorOf = (d: Drawn, s: Shape) => {
  const own = d.styles[d.at.get(s.output)!]?.color ?? '#a89fb1'
  return (ink: Ink): string => (ink === true ? own : css(ink))
}

/** The inside of a drawing. In the color of the output it only shades what is behind it. */
const area = (ink: Ink, color: (i: Ink) => string): string => (ink === true ? weaker(color(ink), 0.14) : color(ink))

function pen(ctx: CanvasRenderingContext2D, s: Stroke, view: View, color: (i: Ink) => string): void {
  ctx.strokeStyle = color(s.ink)
  ctx.lineWidth = Math.max(1, s.width * view.ratio)
  dash(ctx, s.dash, s.width, view.ratio)
}

/** Both ends on the screen's scale, moved to its edges when the line goes on. */
function ends(view: View, [x1, y1, x2, y2]: readonly number[], extend: Extend): [Point, Point] {
  let a: Point = [view.x(x1!), view.y(y1!)]
  let b: Point = [view.x(x2!), view.y(y2!)]
  if (extend === 'none') return [a, b]
  const [left, right] = a[0] <= b[0] ? [a, b] : [b, a]
  if (left[0] === right[0]) {
    // Upright: "left" and "right" have no meaning of their own, so it goes on after its second end.
    const far: Point = [b[0], b[1] >= a[1] ? view.height : 0]
    return extend === 'both' ? [[a[0], 0], [a[0], view.height]] : [a, far]
  }
  const slope = (right[1] - left[1]) / (right[0] - left[0])
  const reach = (x: number): Point => [x, left[1] + (x - left[0]) * slope]
  a = extend === 'left' || extend === 'both' ? reach(Math.min(left[0], 0)) : left
  b = extend === 'right' || extend === 'both' ? reach(Math.max(right[0], view.width)) : right
  return [a, b]
}

const outside = (view: View, a: Point, b: Point): boolean =>
  Math.max(a[0], b[0]) < 0 || Math.min(a[0], b[0]) > view.width || Math.max(a[1], b[1]) < 0 || Math.min(a[1], b[1]) > view.height

function line(ctx: CanvasRenderingContext2D, view: View, s: Of<'line'>, color: (i: Ink) => string): void {
  const [a, b] = ends(view, s.at, s.extend)
  if (outside(view, a, b)) return
  pen(ctx, s.stroke, view, color)
  ctx.beginPath()
  // A level line on a half pixel stays sharp.
  const sharp = a[1] === b[1] ? Math.round(a[1]) + (Math.round(ctx.lineWidth) % 2) / 2 - a[1] : 0
  ctx.moveTo(a[0], a[1] + sharp)
  ctx.lineTo(b[0], b[1] + sharp)
  ctx.stroke()
  ctx.setLineDash([])
  const angle = Math.atan2(b[1] - a[1], b[0] - a[0])
  if (s.heads[0]) head(ctx, a, angle + Math.PI, view.ratio, s.stroke.width)
  if (s.heads[1]) head(ctx, b, angle, view.ratio, s.stroke.width)
  if (s.words?.text) {
    const size = (s.words.size || 11) * view.ratio
    ctx.font = font(size)
    ctx.fillStyle = color(s.words.ink)
    ctx.textAlign = 'center'
    ctx.textBaseline = s.words.down > 0 ? 'top' : 'bottom'
    ctx.fillText(s.words.text, (a[0] + b[0]) / 2, (a[1] + b[1]) / 2 + (s.words.down > 0 ? 2 : -2) * view.ratio)
  }
}

function head(ctx: CanvasRenderingContext2D, [x, y]: Point, angle: number, ratio: number, width: number): void {
  const size = (5 + width * 1.5) * ratio
  ctx.beginPath()
  for (const side of [-1, 1]) {
    ctx.moveTo(x, y)
    ctx.lineTo(x - size * Math.cos(angle + side * 0.45), y - size * Math.sin(angle + side * 0.45))
  }
  ctx.stroke()
}

function box(ctx: CanvasRenderingContext2D, view: View, s: Of<'box'>, color: (i: Ink) => string): void {
  let [left, right] = [view.x(Math.min(s.at[0], s.at[2])), view.x(Math.max(s.at[0], s.at[2]))]
  if (s.extend === 'left' || s.extend === 'both') left = Math.min(left, -4)
  if (s.extend === 'right' || s.extend === 'both') right = Math.max(right, view.width + 4)
  // On a flipped scale the higher price is the lower edge.
  const [y1, y2] = [view.y(s.at[1]), view.y(s.at[3])]
  const [top, bottom] = [Math.min(y1, y2), Math.max(y1, y2)]
  if (outside(view, [left, top], [right, bottom])) return
  const [x, y] = [Math.round(left), Math.round(top)]
  const [w, h] = [Math.max(1, Math.round(right) - x), Math.max(1, Math.round(bottom) - y)]
  if (s.fill !== null) {
    ctx.fillStyle = area(s.fill, color)
    ctx.fillRect(x, y, w, h)
  }
  if (s.stroke) {
    pen(ctx, s.stroke, view, color)
    ctx.strokeRect(x + 0.5, y + 0.5, w - 1, h - 1)
    ctx.setLineDash([])
  }
  if (s.words?.text) inBox(ctx, view, s.words, x, y, w, h, color(s.words.ink))
}

/** Text inside a box, where the words say, in a size that fits when they leave it open. */
function inBox(ctx: CanvasRenderingContext2D, view: View, words: Words, x: number, y: number, w: number, h: number, color: string): void {
  const pad = 3 * view.ratio
  const room = w - 2 * pad
  let size = (words.size || 12) * view.ratio
  ctx.font = font(size)
  let lines = words.text.split('\n')
  const widest = () => Math.max(...lines.map((l) => ctx.measureText(l).width))
  if (!words.size) {
    const fits = Math.min(room / widest(), (h - 2 * pad) / (size * 1.2 * lines.length))
    size = Math.min(40 * view.ratio, size * fits)
    if (size < 5 * view.ratio) return
    ctx.font = font(size)
  } else if (words.wrap) lines = lines.flatMap((l) => wrapped(ctx, l, room))
  const high = size * 1.2
  const total = high * lines.length
  const top = words.down < 0 ? y + pad : words.down > 0 ? y + h - pad - total : y + (h - total) / 2
  // The part of the box that is on screen, so that the words of a long one can be read.
  const [l, r] = [Math.max(x, 0), Math.min(x + w, view.width)]
  const at = words.across < 0 ? l + pad : words.across > 0 ? r - pad : (l + r) / 2
  ctx.fillStyle = color
  ctx.textAlign = words.across < 0 ? 'left' : words.across > 0 ? 'right' : 'center'
  ctx.textBaseline = 'middle'
  lines.forEach((line, i) => ctx.fillText(line, at, top + high * (i + 0.5)))
}

function wrapped(ctx: CanvasRenderingContext2D, line: string, room: number): string[] {
  const out: string[] = []
  let now = ''
  for (const word of line.split(' ')) {
    const more = now ? `${now} ${word}` : word
    if (now && ctx.measureText(more).width > room) {
      out.push(now)
      now = word
    } else now = more
  }
  return [...out, now]
}

const SIGNS: Record<string, Sign> = {
  xcross: 'x',
  cross: 'cross',
  triangleup: 'up',
  triangledown: 'down',
  flag: 'flag',
  circle: 'dot',
  arrowup: 'arrowup',
  arrowdown: 'arrowdown',
  square: 'square',
  diamond: 'diamond',
}

/** Where the box of a label is, seen from its point: -1 is left or above. */
const SIDES: Record<string, [number, number]> = {
  label_up: [0, 1],
  label_down: [0, -1],
  label_left: [1, 0],
  label_right: [-1, 0],
  label_lower_left: [1, -1],
  label_lower_right: [-1, -1],
  label_upper_left: [1, 1],
  label_upper_right: [-1, 1],
}

function label(ctx: CanvasRenderingContext2D, d: Drawn, view: View, s: Of<'label'>, color: (i: Ink) => string): void {
  const x = view.x(s.x)
  if (x < -300 * view.ratio || x > view.width + 300 * view.ratio) return
  let y = view.y(s.y)
  const bar = d.bars[Math.round(s.x)]
  const turn = view.flip ? -1 : 1
  if (s.place === 'above' && bar) y = view.y(bar[2]) - 4 * view.ratio * turn
  if (s.place === 'below' && bar) y = view.y(bar[3]) + 4 * view.ratio * turn
  const size = (s.words.size || 11) * view.ratio
  const lines = s.words.text ? s.words.text.split('\n') : []
  const high = size * 1.25
  ctx.font = font(size)
  const wide = Math.max(0, ...lines.map((l) => ctx.measureText(l).width))
  const total = high * lines.length
  const write = (left: number, top: number, ink: string) => {
    ctx.fillStyle = ink
    ctx.textBaseline = 'middle'
    const side = s.words.across
    ctx.textAlign = side < 0 ? 'left' : side > 0 ? 'right' : 'center'
    const at = side < 0 ? left : side > 0 ? left + wide : left + wide / 2
    lines.forEach((line, i) => ctx.fillText(line, at, top + high * (i + 0.5)))
  }
  const ink = color(s.words.ink)
  const known = SIGNS[s.style]
  if (known) {
    // The text of a sign stands above it, below when the sign is under the bar.
    const mark = Math.max(6, size / view.ratio) * view.ratio
    if (s.ink !== null) {
      ctx.fillStyle = ctx.strokeStyle = color(s.ink)
      sign(ctx, turned(known, view.flip), x, y, mark)
    }
    const under = (s.place === 'below') !== view.flip
    write(x - wide / 2, under ? y + mark * 0.7 : y - mark * 0.7 - total, ink)
    return
  }
  const pad = size * 0.45
  const [w, h] = [wide + 2 * pad, Math.max(total, high * 0.6) + pad]
  const [dx, down] = SIDES[s.style] ?? [0, 0]
  const dy = down * turn
  const corner = dx !== 0 && dy !== 0
  const tip = dx || dy ? size * 0.45 : 0
  const left = dx > 0 ? x + (corner ? 0 : tip) : dx < 0 ? x - w - (corner ? 0 : tip) : x - w / 2
  const top = dy > 0 ? y + tip : dy < 0 ? y - h - tip : y - h / 2
  if (s.ink !== null && s.style !== 'none' && s.style !== 'text_outline') {
    ctx.fillStyle = color(s.ink)
    ctx.beginPath()
    ctx.roundRect(left, top, w, h, Math.min(size * 0.3, h / 2))
    if (corner) {
      const edge = dy > 0 ? top : top + h
      ctx.moveTo(x, y)
      ctx.lineTo(x, edge + dy * pad)
      ctx.lineTo(x + dx * tip * 1.6, edge + dy * 0.5)
    } else if (dy) {
      const edge = dy > 0 ? top + 0.5 : top + h - 0.5
      ctx.moveTo(x, y)
      ctx.lineTo(x - tip, edge)
      ctx.lineTo(x + tip, edge)
    } else if (dx) {
      const edge = dx > 0 ? left + 0.5 : left + w - 0.5
      ctx.moveTo(x, y)
      ctx.lineTo(edge, y - tip)
      ctx.lineTo(edge, y + tip)
    }
    ctx.fill()
  }
  if (s.style === 'text_outline' && s.ink !== null) {
    ctx.strokeStyle = color(s.ink)
    ctx.lineWidth = 3 * view.ratio
    ctx.lineJoin = 'round'
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    lines.forEach((line, i) => ctx.strokeText(line, left + w / 2, top + pad / 2 + high * (i + 0.5)))
  }
  write(left + pad, top + (h - total) / 2, ink)
}

function between(ctx: CanvasRenderingContext2D, view: View, s: Of<'between'>, color: (i: Ink) => string): void {
  const [a1, a2] = ends(view, s.a, s.extend)
  const [b1, b2] = ends(view, s.b, s.extend)
  if (Math.max(a1[0], a2[0], b1[0], b2[0]) < 0 || Math.min(a1[0], a2[0], b1[0], b2[0]) > view.width) return
  ctx.fillStyle = area(s.ink, color)
  ctx.beginPath()
  ctx.moveTo(...a1)
  ctx.lineTo(...a2)
  ctx.lineTo(...b2)
  ctx.lineTo(...b1)
  ctx.fill()
}

function path(ctx: CanvasRenderingContext2D, view: View, s: Of<'path'>, color: (i: Ink) => string): void {
  const points = s.points.map(([x, y]): Point => [view.x(x), view.y(y)])
  const [first, ...rest] = points
  if (!first || points.every(([x]) => x < 0) || points.every(([x]) => x > view.width)) return
  ctx.beginPath()
  ctx.moveTo(...first)
  if (s.curved && points.length > 2) {
    // A smooth line through all points; each piece bends by its neighbours.
    const at = (i: number): Point => (s.closed ? points[(i + points.length) % points.length]! : points[Math.max(0, Math.min(points.length - 1, i))]!)
    const count = s.closed ? points.length : points.length - 1
    for (let i = 0; i < count; i++) {
      const [p0, p1, p2, p3] = [at(i - 1), at(i), at(i + 1), at(i + 2)]
      ctx.bezierCurveTo(
        p1[0] + (p2[0] - p0[0]) / 6,
        p1[1] + (p2[1] - p0[1]) / 6,
        p2[0] - (p3[0] - p1[0]) / 6,
        p2[1] - (p3[1] - p1[1]) / 6,
        p2[0],
        p2[1],
      )
    }
  } else {
    for (const p of rest) ctx.lineTo(...p)
    if (s.closed) ctx.closePath()
  }
  if (s.fill !== null) {
    ctx.fillStyle = area(s.fill, color)
    ctx.fill()
  }
  if (s.stroke) {
    pen(ctx, s.stroke, view, color)
    ctx.stroke()
    ctx.setLineDash([])
  }
}

function table(ctx: CanvasRenderingContext2D, view: View, s: Of<'table'>, color: (i: Ink) => string): void {
  const { ratio } = view
  const columns = Math.max(...s.rows.map((r) => r.length))
  const pad = 4 * ratio
  const letter = (c: Cell, scale: number) => (c.words.size || 11) * ratio * scale
  const sizes = (scale: number) => {
    const wide = Array.from({ length: columns }, () => 0)
    const high = s.rows.map((row) => {
      let most = 0
      row.forEach((cell, c) => {
        if (!cell.span[0]) return
        const size = letter(cell, scale)
        const lines = cell.words.text.split('\n')
        ctx.font = font(size)
        const width = cell.words.text ? Math.max(...lines.map((l) => ctx.measureText(l).width)) + 2 * pad : 0
        if (cell.span[0] === 1) wide[c] = Math.max(wide[c]!, width, (cell.width / 100) * view.width)
        if (cell.span[1] === 1) most = Math.max(most, cell.words.text ? lines.length * size * 1.25 + pad : 0, (cell.height / 100) * view.height)
      })
      return most
    })
    return { wide, high }
  }
  const sum = (list: number[]) => list.reduce((a, b) => a + b, 0)
  let scale = 1
  let { wide, high } = sizes(scale)
  // A table made for a big screen must not cover a phone.
  const fit = Math.min(1, (view.width * 0.62) / sum(wide), (view.height * 0.7) / sum(high))
  if (fit < 1) {
    scale = Math.max(0.55, fit)
    ;({ wide, high } = sizes(scale))
  }
  const [w, h] = [sum(wide), sum(high)]
  const [down, across] = s.place.split('_') as [string, string]
  const gap = 8 * ratio
  const inset = view.table(s.place, h)
  const x0 = Math.round(across === 'left' ? gap : across === 'right' ? view.width - w - gap : (view.width - w) / 2)
  const y0 = Math.round(down === 'top' ? inset : down === 'bottom' ? view.height - h - inset : (view.height - h) / 2 + inset)
  if (s.fill !== null) {
    ctx.fillStyle = color(s.fill)
    ctx.fillRect(x0, y0, w, h)
  }
  let y = y0
  s.rows.forEach((row, r) => {
    let x = x0
    row.forEach((cell, c) => {
      const [cw, ch] = [sum(wide.slice(c, c + cell.span[0])), sum(high.slice(r, r + cell.span[1]))]
      if (cell.span[0]) {
        if (cell.fill !== null) {
          ctx.fillStyle = color(cell.fill)
          ctx.fillRect(Math.floor(x), Math.floor(y), Math.ceil(cw), Math.ceil(ch))
        }
        if (s.lines) {
          pen(ctx, s.lines, view, color)
          ctx.strokeRect(Math.round(x) + 0.5, Math.round(y) + 0.5, Math.round(cw), Math.round(ch))
        }
        if (cell.words.text) {
          const { words } = cell
          const size = letter(cell, scale)
          const lines = words.text.split('\n')
          ctx.font = font(size)
          ctx.fillStyle = words.ink === true ? onto(color(cell.fill ?? true)) : color(words.ink)
          ctx.textAlign = words.across < 0 ? 'left' : words.across > 0 ? 'right' : 'center'
          ctx.textBaseline = 'middle'
          const at = words.across < 0 ? x + pad : words.across > 0 ? x + cw - pad : x + cw / 2
          const total = lines.length * size * 1.25
          const top = words.down < 0 ? y + pad / 2 : words.down > 0 ? y + ch - total - pad / 2 : y + (ch - total) / 2
          lines.forEach((line, i) => ctx.fillText(line, at, top + size * 1.25 * (i + 0.5)))
        }
      }
      x += wide[c]!
    })
    y += high[r]!
  })
  if (s.frame) {
    pen(ctx, s.frame, view, color)
    ctx.strokeRect(x0 + 0.5, y0 + 0.5, w - 1, h - 1)
  }
  ctx.setLineDash([])
}
