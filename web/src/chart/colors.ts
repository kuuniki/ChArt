import type { ColorSet, Prefs } from '../lib/workspace'

export interface CandleColors {
  name: string
  hint: string
  up: string
  down: string
  /** Up and down have changed places. */
  swapped?: boolean
}

export const CANDLES: Record<ColorSet, CandleColors> = {
  garden: { name: 'Leaf and rose', hint: 'Green up, red down', up: '#7cc36a', down: '#e5657a' },
  clear: { name: 'Sky and ember', hint: 'Safe for red-green colour blindness', up: '#5cb3f2', down: '#e8763a' },
  east: { name: 'Rose and leaf', hint: 'Red up, green down', up: '#e5657a', down: '#7cc36a' },
  mono: { name: 'Linen and slate', hint: 'No hue, only light and dark', up: '#ece6ee', down: '#82778f' },
}

// Made once: a chart redraws everything when it is handed another object.
const SWAPPED = Object.fromEntries(
  Object.entries(CANDLES).map(([id, c]) => [id, { ...c, up: c.down, down: c.up, swapped: true }]),
) as Record<ColorSet, CandleColors>

/** The colours of one chart. */
export const chartColors = (prefs: Pick<Prefs, 'colors' | 'flipColors'>, chart: { flip: boolean }): CandleColors =>
  (chart.flip && prefs.flipColors ? SWAPPED : CANDLES)[prefs.colors]

export const withAlpha = (hex: string, alpha: number): string =>
  hex +
  Math.round(alpha * 255)
    .toString(16)
    .padStart(2, '0')
