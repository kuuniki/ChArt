import type { BarTuple } from './types'

/** Index of the first bar with time >= t. */
export function lowerBound(bars: readonly BarTuple[], t: number): number {
  let lo = 0
  let hi = bars.length
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    if (bars[mid]![0] < t) lo = mid + 1
    else hi = mid
  }
  return lo
}

export function isBar(x: unknown): x is BarTuple {
  return Array.isArray(x) && x.length >= 6 && x.every((n) => typeof n === 'number' && Number.isFinite(n))
}

/** Lightweight Charts throws on unsorted or repeated times, so never trust the wire order. */
export function cleanBars(input: readonly unknown[]): BarTuple[] {
  const bars = input.filter(isBar)
  let sorted = true
  for (let i = 1; i < bars.length; i++) {
    if (bars[i]![0] <= bars[i - 1]![0]) {
      sorted = false
      break
    }
  }
  if (sorted) return bars
  const byTime = new Map<number, BarTuple>()
  for (const b of bars) byTime.set(b[0], b)
  return [...byTime.values()].sort((a, b) => a[0] - b[0])
}

/** Puts one live bar in place. Mutates `bars`; returns its index, or -1 when it is older than all we hold. */
export function applyLive(bars: BarTuple[], bar: BarTuple): number {
  const last = bars[bars.length - 1]
  if (!last || bar[0] > last[0]) return bars.push(bar) - 1
  if (bar[0] === last[0]) {
    bars[bars.length - 1] = bar
    return bars.length - 1
  }
  const i = lowerBound(bars, bar[0])
  if (i === 0 && bars[0]![0] !== bar[0]) return -1
  if (bars[i]![0] === bar[0]) bars[i] = bar
  else bars.splice(i, 0, bar)
  return i
}

export function mergeOlder(bars: readonly BarTuple[], older: readonly BarTuple[]): BarTuple[] {
  const first = bars[0]
  if (!first) return [...older]
  return [...older.slice(0, lowerBound(older, first[0])), ...bars]
}

/**
 * Lays a freshly fetched newest page over what we hold. If the page starts after our last bar there
 * may be a hole between them, so the old bars go: scrolling back fetches them again without a gap.
 */
export function mergeRecent(
  bars: readonly BarTuple[],
  recent: readonly BarTuple[],
): { bars: BarTuple[]; replaced: boolean } {
  const start = recent[0]
  const last = bars[bars.length - 1]
  if (!start) return { bars: [...bars], replaced: false }
  if (!last || start[0] > last[0]) return { bars: [...recent], replaced: true }
  const end = recent[recent.length - 1]!
  const head = bars.slice(0, lowerBound(bars, start[0]))
  const tail = bars.slice(lowerBound(bars, end[0] + 1))
  return { bars: [...head, ...recent, ...tail], replaced: head.length === 0 }
}
