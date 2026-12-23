import { timeToPos } from './axis'
import { distToSegment, insidePolygon, type Box } from './geometry'
import { boundsOf } from './render'
import { TOOLS, type Shape, type ShapeContext } from './tools'
import type { BarLike, Drawing, Px } from './types'

/** Everything needed to turn times and prices into pixels for one paint. */
export interface Camera {
  readonly w: number
  readonly h: number
  /** x of bar 0 and the distance between bars. */
  readonly x0: number
  readonly spacing: number
  readonly tf: number
  readonly bars: readonly BarLike[]
  /** Turns a time into the label of the daily bar it belongs to, where days do not begin at midnight UTC. */
  align(time: number): number
  /** Changes when `bars` or `tf` change in a way that moves times. */
  readonly barsKey: string
  y(price: number): number
  price(value: number): string
  textWidth(text: string, size: number): number
}

export interface Placed {
  readonly drawing: Drawing
  readonly shapes: readonly Shape[]
  readonly box: Box
}

/** Wide enough for the longest label that can hang over a drawing's side. */
const MARGIN = 220

/** Position of a time, counted in bars. */
export const posOf = (cam: Camera, time: number, snap = true): number =>
  timeToPos(cam.bars, cam.tf, cam.tf >= 86400 ? cam.align(time) : time, snap)

/** Positions in bars survive panning and zooming, so they are only worked out again when bars change. */
export class Positions {
  private key = ''
  private cache = new WeakMap<Drawing, number[]>()

  of(d: Drawing, cam: Camera): readonly number[] {
    if (cam.barsKey !== this.key) {
      this.key = cam.barsKey
      this.cache = new WeakMap()
    }
    let pos = this.cache.get(d)
    if (!pos) {
      const snap = d.kind !== 'brush'
      pos = d.points.map((p) => posOf(cam, p.time, snap))
      this.cache.set(d, pos)
    }
    return pos
  }
}

export function pixels(d: Drawing, pos: readonly number[], cam: Camera): Px[] {
  return d.points.map((p, i) => ({ x: cam.x0 + pos[i]! * cam.spacing, y: cam.y(p.price) }))
}

const contextOf = (cam: Camera, bars: readonly number[]): ShapeContext => ({
  w: cam.w,
  h: cam.h,
  tf: cam.tf,
  y: cam.y,
  price: cam.price,
  textWidth: cam.textWidth,
  bars,
})

export function place(d: Drawing, positions: Positions, cam: Camera): Placed | null {
  const tool = TOOLS[d.kind]
  const pos = positions.of(d, cam)
  if (!tool.wide) {
    let from = Infinity
    let to = -Infinity
    for (const p of pos) {
      if (p < from) from = p
      if (p > to) to = p
    }
    if (cam.x0 + to * cam.spacing < -MARGIN || cam.x0 + from * cam.spacing > cam.w + MARGIN) return null
  }
  const px = pixels(d, pos, cam)
  if (px.some((p) => !Number.isFinite(p.x) || !Number.isFinite(p.y))) return null
  const shapes = tool.shapes(d, px, contextOf(cam, pos))
  if (shapes.length === 0) return null
  const box = boundsOf(shapes)
  if (box.x1 < -8 || box.x0 > cam.w + 8 || box.y1 < -8 || box.y0 > cam.h + 8) return null
  return { drawing: d, shapes, box }
}

export function handlesOf(d: Drawing, positions: Positions, cam: Camera): Px[] {
  const pos = positions.of(d, cam)
  return TOOLS[d.kind].handles(pixels(d, pos, cam), contextOf(cam, pos))
}

/** Distance from a pixel to a drawing; its filled inside counts as `reach` away, so lines win over areas. */
export function distance(p: Placed, at: Px, reach: number): number {
  const { box } = p
  if (at.x < box.x0 - reach || at.x > box.x1 + reach || at.y < box.y0 - reach || at.y > box.y1 + reach) return Infinity
  let best = Infinity
  for (const s of p.shapes) {
    if (s.t === 'area') {
      if (insidePolygon(at, s.pts)) best = Math.min(best, reach)
    } else if (s.t === 'label') {
      if (at.x >= s.box.x0 && at.x <= s.box.x1 && at.y >= s.box.y0 && at.y <= s.box.y1) best = 0
    } else {
      for (let i = 1; i < s.pts.length; i++) best = Math.min(best, distToSegment(at, s.pts[i - 1]!, s.pts[i]!) - s.width / 2)
    }
  }
  return best
}

export interface Hit {
  readonly drawing: Drawing
  /** False when only the filled inside was touched. */
  readonly edge: boolean
}

/** The nearest drawing within `reach` px. The topmost one wins a tie. */
export function pick(placed: readonly Placed[], at: Px, reach: number): Hit | null {
  let best: Placed | null = null
  let near = Infinity
  for (const p of placed) {
    const d = distance(p, at, reach)
    if (d <= reach && d <= near) {
      best = p
      near = d
    }
  }
  return best ? { drawing: best.drawing, edge: near < reach } : null
}
