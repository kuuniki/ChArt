import { describe, expect, it } from 'vitest'
import { barsNeeded, freshIndicator, labelOf, migrateIndicators, settingsOf } from '../../src/indicators/config'
import type { Meta } from '../../src/indicators/types'

const line = { id: 'ma', name: 'Average', plot: 'line', color: '#e8b84a' }
const meta = (part: object): Meta =>
  ({ id: 'ema', name: 'EMA', short: 'EMA', group: 'averages', outputs: [line], params: [], ...part }) as unknown as Meta
const length = { id: 'length', name: 'Length', type: 'int', default: 9, min: 1, max: 5000 }
const source = { id: 'source', name: 'Source', type: 'source', default: 'close' }
const ema = meta({ params: [length, source] })

let next = 0
const id = () => `new${next++}`

describe('saved indicators', () => {
  it('survive damaged and newer data', () => {
    const got = migrateIndicators(
      [
        { id: 'a', kind: 'ema', settings: { length: 20, bad: [1], worse: Infinity }, future: 'kept' },
        { id: 'a', kind: 'not-known-yet', settings: null },
        { id: 'x' },
        7,
        { id: 'b', kind: 'rsi', off: true, styles: { rsi: { color: 'red', width: 9 }, ma: { color: '#ABCDEF', width: 2, off: true } } },
      ],
      id,
    )
    expect(got.map((c) => c.kind)).toEqual(['ema', 'not-known-yet', 'rsi'])
    expect(got[0]).toMatchObject({ id: 'a', settings: { length: 20 }, future: 'kept', off: false })
    expect(new Set(got.map((c) => c.id)).size).toBe(3)
    expect(got[2]).toMatchObject({ off: true, styles: { rsi: {}, ma: { color: '#ABCDEF', width: 2, off: true } } })
    expect(migrateIndicators('no', id)).toEqual([])
  })

  it('use the default for a value the setting does not accept', () => {
    const at = (settings: Record<string, number | string>) => settingsOf(ema, { id: 'a', kind: 'ema', settings })
    expect(at({ length: 50 })).toEqual({ length: 50, source: 'close' })
    expect(at({ length: 0.5 })['length']).toBe(9)
    expect(at({ length: 99999 })['length']).toBe(9)
    expect(at({ length: 'x' })['length']).toBe(9)
  })
})

describe('names', () => {
  it('show the numbers, and words only when changed', () => {
    expect(labelOf(ema, { id: 'a', kind: 'ema', settings: {} })).toBe('EMA 9')
    expect(labelOf(ema, { id: 'a', kind: 'ema', settings: { length: 20, source: 'hl2' } })).toBe('EMA 20 hl2')
  })
})

describe('a second average', () => {
  it('gets the next length and a colour of its own', () => {
    const first = freshIndicator(ema, [], 'a')
    const second = freshIndicator(ema, [first], 'b')
    const third = freshIndicator(ema, [first, second], 'c')
    expect(first.settings).toEqual({})
    expect(second.settings).toEqual({ length: 21 })
    expect(third.settings).toEqual({ length: 50 })
    const colours = [second, third].map((c) => c.styles!['ma']!.color)
    expect(new Set(['#e8b84a', ...colours]).size).toBe(3)
  })
})

describe('run-up', () => {
  it('asks for enough history for long averages and for whole periods', () => {
    expect(barsNeeded(ema, { id: 'a', kind: 'ema', settings: { length: 200 } }, 900)).toBeGreaterThanOrEqual(1300)
    const vwap = meta({ params: [{ id: 'anchor', name: 'Anchor', type: 'choice', default: 'Session', options: ['Session', 'Week'] }] })
    expect(barsNeeded(vwap, { id: 'a', kind: 'vwap', settings: {} }, 900)).toBeGreaterThanOrEqual(2 * 96)
    expect(barsNeeded(vwap, { id: 'a', kind: 'vwap', settings: { anchor: 'Week' } }, 60)).toBeLessThanOrEqual(4000)
  })
})
