import { bucketStart, tfSeconds, type Timeframe } from './timeframe'
import type { Session } from './types'

/** When the bar that is forming ends and how long it lasts, or when the market opens again. */
export type BarClock = { end: number; size: number } | { opens: number | null }

const week = (day: number): number => bucketStart(day, '1W')

/** `sessions` is null for markets that never close. Mirrors `crates/core/src/calendar.rs`. */
export function barClock(now: number, tf: Timeframe, sessions: readonly Session[] | null): BarClock {
  const size = tfSeconds(tf)
  if (!sessions) return { end: bucketStart(now, tf) + size, size }
  const at = sessions.findIndex(([, , close]) => now < close)
  if (at < 0) return { opens: null }
  const [day, open, close] = sessions[at]!
  if (tf === '1W') {
    const same = sessions.filter((s) => week(s[0]) === week(day))
    const first = same[0]![1]
    const last = same.at(-1)![2]
    // Overnight the week goes on; over the weekend the next one has not begun.
    return now < first ? { opens: first } : { end: last, size: last - first }
  }
  if (now < open) return { opens: open }
  if (tf === '1D') return { end: close, size: close - open }
  const start = open + Math.floor((now - open) / size) * size
  const end = Math.min(start + size, close)
  return { end, size: end - start }
}
