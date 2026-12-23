import type { Results } from './types'

/** The account at a moment. */
export interface Point {
  t: number
  value: number
}

/** The account after each closed trade, from the first bar on. Trades that end together make one point. */
export function accountOf(r: Results): Point[] {
  const points: Point[] = [{ t: r.from, value: r.capital }]
  let value = r.capital
  for (const trade of r.trades) {
    value += trade.profit
    const last = points.at(-1)!
    if (last.t === trade.end) last.value = value
    else points.push({ t: trade.end, value })
  }
  return points
}

export interface Figures {
  /** All of these are parts of one, and NaN without a closed trade. */
  won: number
  average: number
  best: number
  worst: number
  /** Money won for each one lost. Infinite when nothing was lost. */
  factor: number
}

export function figuresOf(r: Results): Figures {
  const n = r.trades.length
  if (!n) return { won: NaN, average: NaN, best: NaN, worst: NaN, factor: NaN }
  let [sum, best, worst] = [0, -Infinity, Infinity]
  for (const { part } of r.trades) {
    sum += part
    best = Math.max(best, part)
    worst = Math.min(worst, part)
  }
  return { won: r.won / n, average: sum / n, best, worst, factor: r.gains / r.losses }
}

/** Whether both say the same, so that nothing has to be drawn again. */
export const sameResults = (a: Results | null, b: Results | null): boolean =>
  a === b ||
  (a !== null &&
    b !== null &&
    a.bars === b.bars &&
    a.from === b.from &&
    a.net === b.net &&
    a.trades.length === b.trades.length &&
    a.open.length === b.open.length &&
    a.hold === b.hold &&
    a.open.every((t, i) => t.profit === b.open[i]!.profit))
