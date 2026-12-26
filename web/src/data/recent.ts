// The last day of a symbol, and how it did over a week and a month: what the quotes do not say.
import { signal, type Signal } from '@preact/signals'
import { cleanBars } from '../lib/bars'
import type { BarTuple } from '../lib/types'
import { api } from './api'

export interface Day {
  /** Closing prices over the day, oldest first, few enough to draw a small line with. */
  closes: number[]
  high: number
  low: number
  volume: number
  /** The volume counts only part of the market's in the newest bars. */
  partial: boolean
}

export interface Long {
  /** Change over seven and over thirty days, as a share. Null when the history is shorter. */
  week: number | null
  month: number | null
}

const DAY = 86400
/** Old enough to ask again. The live price is added by whoever draws it, so this need not be often. */
const STALE = 5 * 60_000
/** Requests at once, so that a long list does not ask a source for everything in one go. */
const AT_ONCE = 4

/** The bars of the day that ends with the newest one: for a market that closes, its last session. */
export function dayOf(bars: readonly BarTuple[], points = 32, partialFrom = Infinity): Day | null {
  const last = bars.at(-1)
  if (!last) return null
  const day = bars.filter((b) => b[0] > last[0] - DAY)
  const step = Math.max(1, Math.ceil(day.length / points))
  // Counted from the end, so that the newest price is always the line's last point.
  const closes = day.filter((_, i) => (day.length - 1 - i) % step === 0).map((b) => b[4])
  return {
    closes,
    high: Math.max(...day.map((b) => b[2])),
    low: Math.min(...day.map((b) => b[3])),
    volume: day.reduce((sum, b) => sum + b[5], 0),
    partial: partialFrom <= last[0],
  }
}

/** From daily bars: the newest close against the last one from that long ago or earlier. */
export function longOf(bars: readonly BarTuple[]): Long {
  const last = bars.at(-1)
  const since = (days: number): number | null => {
    if (!last) return null
    const then = bars.findLast((b) => b[0] <= last[0] - days * DAY)
    return then ? last[4] / then[4] - 1 : null
  }
  return { week: since(7), month: since(30) }
}

const queue: (() => Promise<void>)[] = []
let running = 0
function next(): void {
  while (running < AT_ONCE && queue.length) {
    running++
    void queue.shift()!().finally(() => {
      running--
      next()
    })
  }
}

function remembered<T>(tf: '15m' | '1D', limit: number, read: (bars: BarTuple[], partialFrom?: number) => T): (symbol: string) => Signal<T | null> {
  const known = new Map<string, { value: Signal<T | null>; asked: number }>()
  return (symbol) => {
    let entry = known.get(symbol)
    if (!entry) known.set(symbol, (entry = { value: signal<T | null>(null), asked: 0 }))
    const found = entry
    if (Date.now() - found.asked > STALE) {
      found.asked = Date.now()
      queue.push(async () => {
        try {
          const answer = await api.candles(symbol, tf, null, limit)
          found.value.value = read(cleanBars(answer.bars), answer.partial_from)
        } catch {
          // What was known stays; the next look asks again after a while.
        }
      })
      next()
    }
    return found.value
  }
}

/** Both return what is known and fetch anew when it is old. Call them while rendering. */
export const daySignal = remembered('15m', 120, (bars, partialFrom) => dayOf(bars, undefined, partialFrom))
export const longSignal = remembered('1D', 40, (bars) => longOf(bars))
