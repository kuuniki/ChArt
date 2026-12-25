import { describe, expect, it } from 'vitest'
import { CANDLES, chartColors } from '../src/chart/colors'
import { COLOR_SETS } from '../src/lib/workspace'

describe('candle colours', () => {
  it('change places on a flipped chart, in every set, unless that is switched off', () => {
    for (const colors of COLOR_SETS) {
      const prefs = { colors, flipColors: true }
      const { up, down } = CANDLES[colors]
      expect(chartColors(prefs, { flip: false })).toBe(CANDLES[colors])
      expect(chartColors(prefs, { flip: true })).toMatchObject({ up: down, down: up, swapped: true })
      expect(chartColors({ colors, flipColors: false }, { flip: true })).toBe(CANDLES[colors])
      // A chart redraws everything when it is handed another object, so it must be the same one.
      expect(chartColors(prefs, { flip: true })).toBe(chartColors(prefs, { flip: true }))
    }
  })
})
