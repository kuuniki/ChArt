import { bucketStart, TIMEFRAMES, tfSeconds, type Timeframe } from '../lib/timeframe'
import type { BarTuple } from '../lib/types'

/** Same rule as `Timeframe::base` in crates/core: the largest native size that divides `tf`; weeks only from days. */
export function baseOf(tf: Timeframe, native: readonly Timeframe[]): Timeframe {
  if (tf === '1W') return '1D'
  const size = tfSeconds(tf)
  const fit = TIMEFRAMES.filter((n) => native.includes(n) && tfSeconds(n) <= size && size % tfSeconds(n) === 0)
  const base = fit[fit.length - 1]
  if (!base) throw new Error(`No native timeframe divides ${tf}`)
  return base
}

/** Smallest bar boundary that is not before `t`. */
export function bucketCeil(t: number, tf: Timeframe): number {
  const start = bucketStart(t, tf)
  return start === t ? t : start + tfSeconds(tf)
}

/** Summing volumes leaves float noise. */
export const tidy = (v: number): number => Math.round(v * 1e8) / 1e8

/** Folds ascending bars into `tf` buckets. A bucket whose first bars are missing comes out partial. */
export function aggregate(bars: readonly BarTuple[], tf: Timeframe): BarTuple[] {
  const out: BarTuple[] = []
  for (const b of bars) {
    const start = bucketStart(b[0], tf)
    const last = out[out.length - 1]
    if (last && last[0] === start) {
      last[2] = Math.max(last[2], b[2])
      last[3] = Math.min(last[3], b[3])
      last[4] = b[4]
      last[5] += b[5]
    } else out.push([start, b[1], b[2], b[3], b[4], b[5]])
  }
  for (const b of out) b[5] = tidy(b[5])
  return out
}

export function saneBar(b: BarTuple): boolean {
  const [t, o, h, l, c, v] = b
  return (
    b.every(Number.isFinite) && Number.isInteger(t) && l > 0 && l <= Math.min(o, c) && h >= Math.max(o, c) && v >= 0
  )
}

/** Drops nonsense, sorts, and keeps the last of any repeated time. */
export function orderBars(bars: readonly BarTuple[]): BarTuple[] {
  const byTime = new Map<number, BarTuple>()
  for (const b of bars) if (saneBar(b)) byTime.set(b[0], b)
  return [...byTime.values()].sort((a, b) => a[0] - b[0])
}
