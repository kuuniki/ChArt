import { describe, expect, it } from 'vitest'
import { accountOf, figuresOf, sameResults } from '../src/indicators/results'
import type { Results, Trade } from '../src/indicators/types'
import { formatMoney, formatSpan } from '../src/lib/format'

const trade = (end: number, profit: number, part: number): Trade => ({
  long: true,
  qty: 1,
  entry: 100,
  start: end - 3600,
  exit: 100 + profit,
  end,
  profit,
  part,
  name: 'Long',
  exit_name: '',
})
const results = (trades: Trade[], more: Partial<Results> = {}): Results => ({
  capital: 1000,
  net: trades.reduce((sum, t) => sum + t.profit, 0),
  gains: trades.reduce((sum, t) => sum + Math.max(0, t.profit), 0),
  losses: trades.reduce((sum, t) => sum - Math.min(0, t.profit), 0),
  won: trades.filter((t) => t.profit > 0).length,
  lost: trades.filter((t) => t.profit < 0).length,
  fees: 0,
  drawdown: 0,
  drawdown_part: 0,
  hold: 0,
  bars: 100,
  from: 0,
  trades,
  open: [],
  ...more,
})

describe('results of a strategy', () => {
  it('follow the account from trade to trade, with those that end together as one', () => {
    const r = results([trade(7200, 50, 0.05), trade(7200, 10, 0.01), trade(9000, -30, -0.03)])
    expect(accountOf(r)).toEqual([
      { t: 0, value: 1000 },
      { t: 7200, value: 1060 },
      { t: 9000, value: 1030 },
    ])
  })

  it('sum up the trades', () => {
    const f = figuresOf(results([trade(1, 50, 0.05), trade(2, 10, 0.01), trade(3, -30, -0.03), trade(4, 0, 0)]))
    expect(f.won).toBe(0.5)
    expect(f.average).toBeCloseTo(0.0075)
    expect([f.best, f.worst, f.factor]).toEqual([0.05, -0.03, 2])
  })

  it('have no figures without a trade, and no end when nothing was lost', () => {
    expect(figuresOf(results([])).won).toBeNaN()
    expect(figuresOf(results([trade(1, 5, 0.1)])).factor).toBe(Infinity)
  })

  it('are only drawn again when they changed', () => {
    const a = results([trade(1, 5, 0.1)], { open: [trade(2, 1, 0.1)] })
    expect(sameResults(a, structuredClone(a))).toBe(true)
    expect(sameResults(a, { ...a, open: [trade(2, 2, 0.1)] })).toBe(false)
    expect(sameResults(null, a)).toBe(false)
  })
})

describe('amounts and lengths of time', () => {
  it('keep their sign and lose decimals that say nothing', () => {
    expect([1234.5, -0.004, -12, 250000.4].map((v) => formatMoney(v))).toEqual(['+1,234.50', '0.00', '−12.00', '+250,000'])
    expect(formatMoney(1000, false)).toBe('1,000.00')
  })

  it('name the two largest units', () => {
    expect([90 * 60, 3600, 86400 * 3 + 4 * 3600 + 60, 86400 + 60, 0].map(formatSpan)).toEqual(['1h 30m', '1h', '3d 4h', '1d', '0m'])
  })
})
