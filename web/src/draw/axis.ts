import type { BarLike } from './types'

/** Index of the last bar that opens at or before `t`; -1 when `t` is before all bars. */
export function barAt(bars: readonly BarLike[], t: number): number {
  let lo = 0
  let hi = bars.length
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    if (bars[mid]![0] <= t) lo = mid + 1
    else hi = mid
  }
  return lo - 1
}

/**
 * Maps times to positions counted in bars, where bar `i` is centred on `i`.
 *
 * `snap` puts a time on the bar that contains it: a line drawn on a 15m low must touch that same low
 * on the 4h candle, not float beside it. Without `snap` the position is proportional, which keeps the
 * shape of brush strokes. A time where bars are missing has no bar of its own, so it always lands
 * proportionally between its neighbours. Outside the loaded bars the axis continues at one bar per `size`.
 */
export function timeToPos(bars: readonly BarLike[], size: number, t: number, snap: boolean): number {
  const n = bars.length
  if (n === 0) return 0
  const first = bars[0]![0]
  const last = bars[n - 1]![0]
  if (t < first) return snap ? Math.floor((t - first) / size) : (t - first) / size
  if (t >= last) return n - 1 + (snap ? Math.floor((t - last) / size) : (t - last) / size)
  const i = barAt(bars, t)
  const open = bars[i]![0]
  const next = bars[i + 1]![0]
  if (snap && t < open + size) return i
  return i + (t - open) / (next - open)
}

/** The inverse of the proportional mapping; for a whole position it is the bar's open time. */
export function posToTime(bars: readonly BarLike[], size: number, pos: number): number {
  const n = bars.length
  if (n === 0) return 0
  if (pos <= 0) return bars[0]![0] + pos * size
  if (pos >= n - 1) return bars[n - 1]![0] + (pos - n + 1) * size
  const i = Math.floor(pos)
  const open = bars[i]![0]
  return open + (pos - i) * (bars[i + 1]![0] - open)
}

/**
 * Moves a time by whole bars. A time inside a bar keeps its distance from the bar's open, so moving a
 * 15m drawing on the 4h chart does not throw away its finer position.
 */
export function shiftTime(bars: readonly BarLike[], size: number, t: number, by: number, snap: boolean): number {
  if (by === 0) return t
  if (!snap) return Math.round(posToTime(bars, size, timeToPos(bars, size, t, false) + by))
  const at = Math.round(timeToPos(bars, size, t, true))
  const inside = t - posToTime(bars, size, at)
  const keep = inside >= 0 && inside < size ? inside : 0
  return Math.round(posToTime(bars, size, at + by) + keep)
}
