import type { BarTuple } from '../lib/types'

export const CHART_TYPES = ['candles', 'hollow', 'heikin', 'bars', 'line', 'area'] as const
export type ChartType = (typeof CHART_TYPES)[number]

export const TYPE_NAMES: Record<ChartType, string> = {
  candles: 'Candles',
  hollow: 'Hollow candles',
  heikin: 'Heikin Ashi',
  bars: 'Bars',
  line: 'Line',
  area: 'Area',
}

export type Averaged = [open: number, high: number, low: number, close: number]

/** Heikin Ashi from bar `from` on. Each bar builds on the one before it, so the rest of `into` has to be there. */
export function heikin(bars: readonly BarTuple[], into: Averaged[], from = 0): void {
  into.length = Math.min(into.length, from)
  for (let i = into.length; i < bars.length; i++) {
    const [, o, h, l, c] = bars[i]!
    const before = into[i - 1]
    const open = before ? (before[0] + before[3]) / 2 : (o + c) / 2
    const close = (o + h + l + c) / 4
    into.push([open, Math.max(h, open, close), Math.min(l, open, close), close])
  }
}
