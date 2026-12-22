import type { ColorSet } from '../lib/workspace'

export interface CandleColors {
  name: string
  hint: string
  up: string
  down: string
}

export const CANDLES: Record<ColorSet, CandleColors> = {
  garden: { name: 'Leaf and rose', hint: 'Green up, red down', up: '#7cc36a', down: '#e5657a' },
  clear: { name: 'Sky and ember', hint: 'Safe for red-green colour blindness', up: '#5cb3f2', down: '#e8763a' },
  east: { name: 'Rose and leaf', hint: 'Red up, green down', up: '#e5657a', down: '#7cc36a' },
  mono: { name: 'Linen and slate', hint: 'No hue, only light and dark', up: '#ece6ee', down: '#82778f' },
}

export const withAlpha = (hex: string, alpha: number): string =>
  hex +
  Math.round(alpha * 255)
    .toString(16)
    .padStart(2, '0')
