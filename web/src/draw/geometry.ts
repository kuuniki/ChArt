import type { Px } from './types'

export interface Box {
  x0: number
  y0: number
  x1: number
  y1: number
}

export function distToSegment(p: Px, a: Px, b: Px): number {
  const dx = b.x - a.x
  const dy = b.y - a.y
  const len = dx * dx + dy * dy
  const t = len === 0 ? 0 : Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / len))
  return Math.hypot(p.x - a.x - t * dx, p.y - a.y - t * dy)
}

export function insidePolygon(p: Px, pts: readonly Px[]): boolean {
  let inside = false
  for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
    const a = pts[i]!
    const b = pts[j]!
    if (a.y > p.y !== b.y > p.y && p.x < ((b.x - a.x) * (p.y - a.y)) / (b.y - a.y) + a.x) inside = !inside
  }
  return inside
}

/**
 * The part of the line through `a` and `b` inside the box. `back` and `ahead` say whether it runs on
 * past `a` and past `b`. Null when nothing is visible.
 */
export function clipLine(a: Px, b: Px, box: Box, back: boolean, ahead: boolean): [Px, Px] | null {
  const dx = b.x - a.x
  const dy = b.y - a.y
  let from = back ? -Infinity : 0
  let to = ahead ? Infinity : 1
  if (dx === 0 && dy === 0) return a.x >= box.x0 && a.x <= box.x1 && a.y >= box.y0 && a.y <= box.y1 ? [a, b] : null
  const sides: [number, number][] = [
    [-dx, a.x - box.x0],
    [dx, box.x1 - a.x],
    [-dy, a.y - box.y0],
    [dy, box.y1 - a.y],
  ]
  for (const [p, q] of sides) {
    if (p === 0) {
      if (q < 0) return null
    } else if (p < 0) from = Math.max(from, q / p)
    else to = Math.min(to, q / p)
  }
  if (from > to) return null
  return [
    { x: a.x + from * dx, y: a.y + from * dy },
    { x: a.x + to * dx, y: a.y + to * dy },
  ]
}

/** Ramer-Douglas-Peucker, returning the indexes to keep. Iterative, because strokes can be long. */
export function simplify(pts: readonly Px[], tolerance: number): number[] {
  if (pts.length < 3) return pts.map((_, i) => i)
  const keep = new Set([0, pts.length - 1])
  const stack: [number, number][] = [[0, pts.length - 1]]
  while (stack.length > 0) {
    const [a, b] = stack.pop()!
    let far = 0
    let at = -1
    for (let i = a + 1; i < b; i++) {
      const d = distToSegment(pts[i]!, pts[a]!, pts[b]!)
      if (d > far) {
        far = d
        at = i
      }
    }
    if (far > tolerance) {
      keep.add(at)
      stack.push([a, at], [at, b])
    }
  }
  return [...keep].sort((x, y) => x - y)
}
