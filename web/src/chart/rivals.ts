import type { BarTuple } from '../lib/types'

export const MOST_RIVALS = 3
/** Colors of the symbols that a chart is compared with, unlike those of candles. */
export const RIVAL_COLORS = ['#5aa9f5', '#f0a04b', '#b58cf0'] as const

/** A second symbol on a chart. */
export interface Rival {
  symbol: string
  color: string
}

/**
 * The closes of another symbol at the bars of a chart, from bar `from` on. Only the chart's own times are used:
 * every other time would push its bars apart. A market that is closed keeps its last price; NaN before its first bar.
 */
export function closesAt(bars: readonly BarTuple[], rival: readonly BarTuple[], from = 0): number[] {
  const out: number[] = []
  let k = -1
  for (let i = from; i < bars.length; i++) {
    const t = bars[i]![0]
    if (k < 0 && from > 0) {
      let lo = 0
      let hi = rival.length
      while (lo < hi) {
        const mid = (lo + hi) >> 1
        if (rival[mid]![0] <= t) lo = mid + 1
        else hi = mid
      }
      k = lo - 1
    }
    while (k + 1 < rival.length && rival[k + 1]![0] <= t) k++
    out.push(rival[k]?.[4] ?? NaN)
  }
  return out
}
