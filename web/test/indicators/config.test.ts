import { describe, expect, it } from 'vitest'
import { barsNeeded, freshIndicator, labelOf, lineColors, migrateIndicators, settingsOf } from '../../src/indicators/config'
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

describe('a new line over the candles', () => {
  const edge = (id: string) => ({ id, name: id, plot: 'line', color: '#3790c9' })
  const bands = meta({ id: 'bb', group: 'bands', pane: 'overlay', outputs: [{ ...line, id: 'basis' }, edge('upper'), edge('lower')] })
  const kinds: Record<string, Meta> = { ema: meta({ pane: 'overlay' }), bb: bands }
  const find = (kind: string) => kinds[kind]
  const first = freshIndicator(ema, [], 'a', find)
  const second = freshIndicator(ema, [first], 'b', find)

  it('takes colours that no other line there has', () => {
    const made = freshIndicator(bands, [first, second], 'c', find)
    const { basis, upper, lower } = made.styles!
    // Honey and sky are taken by the two averages.
    expect(second.styles!['ma']!.color).toBe('#3790c9')
    expect(basis!.color).toBe('#c47901')
    expect(upper!.color).toBe('#49d6f6')
    // The edges of a band shared a colour, and still do.
    expect(lower!.color).toBe(upper!.color)
  })

  it('keeps its own colours when they are free', () => {
    expect(freshIndicator(bands, [], 'c', find).styles).toBeUndefined()
    // The colour of a line that was changed counts, not the one it began with.
    const moved = { ...first, styles: { ma: { color: '#b095ff' } } }
    expect(freshIndicator(bands, [moved], 'c', find).styles).toBeUndefined()
  })

  it('never gets the green and rose of the candles, and gives up when the palette is used up', () => {
    const many: ReturnType<typeof freshIndicator>[] = []
    for (let i = 0; i < 12; i++) many.push(freshIndicator(ema, many, `e${i}`, find))
    const colours = many.map((c) => c.styles?.['ma']?.color ?? '#e8b84a')
    expect(colours).not.toContain('#7cc36a')
    expect(colours).not.toContain('#e5657a')
    expect(new Set(colours.slice(0, 8)).size).toBe(8)
    expect(many[11]!.styles).toBeUndefined()
  })

  it('keeps away from the colour of a symbol that the chart is compared with', () => {
    // Sky is the line of the other symbol, so the second average takes the next colour.
    expect(freshIndicator(ema, [first], 'b', find, ['#3790C9']).styles!['ma']!.color).toBe('#c47901')
    // A band that starts in sky moves away too, and its edges still share one colour.
    const { upper, lower } = freshIndicator(bands, [], 'c', find, ['#3790c9']).styles!
    expect(upper!.color).toBe('#c47901')
    expect(lower!.color).toBe('#c47901')
  })

  it('tells which colours its lines have, for whatever else is drawn there', () => {
    const rsi = meta({ id: 'rsi', group: 'momentum', pane: 'separate', outputs: [{ ...line, color: '#b095ff' }] })
    const apart = { id: 'r', kind: 'rsi', settings: {} }
    const all = (kind: string) => (kind === 'rsi' ? rsi : find(kind))
    expect([...lineColors([first, second, apart], all)].sort()).toEqual(['#3790c9', '#e8b84a'])
  })

  it('is left alone in a pane of its own', () => {
    const rsi = meta({ id: 'rsi', group: 'momentum', pane: 'separate' })
    expect(freshIndicator(rsi, [first, second], 'c', find).styles).toBeUndefined()
    // And such a pane takes no colour away from the lines over the candles.
    const apart = { id: 'r', kind: 'rsi', settings: {} }
    expect(freshIndicator(ema, [apart], 'd', (kind) => (kind === 'rsi' ? rsi : find(kind))).styles).toBeUndefined()
  })
})

describe("a script's lines", () => {
  const script = (outputs: { color: string; tint?: string }[], pane = 'overlay') =>
    meta({
      id: 'script:x',
      name: 'Script',
      short: 'Script',
      group: 'script',
      pane,
      outputs: outputs.map((o, i) => ({ id: `p${i}`, name: `p${i}`, plot: 'line', ...o })),
    })
  const find = (kind: string) => (kind === 'ema' ? ema : undefined)
  // One average in sky is already on the chart.
  const present = [{ id: 'a', kind: 'ema', settings: {}, styles: { ma: { color: '#3790c9' } } }]
  const luma = (hex: string) => {
    const [r, g, b] = [1, 3, 5].map((i) => {
      const c = parseInt(hex.slice(i, i + 2), 16) / 255
      return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
    })
    return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!
  }
  // Checked here by hand, not with the code under test.
  const seen = (hex: string) => (Math.max(luma(hex), luma('#1b1820')) + 0.05) / (Math.min(luma(hex), luma('#1b1820')) + 0.05)

  it('keeps its colours, unless one is the colour of a line already there', () => {
    const made = freshIndicator(script([{ color: '#3790c9' }, { color: '#7cc36a' }]), present, 'b', find)
    // Sky is taken. The first colour of the palette that is free takes its place.
    expect(made.styles!['p0']!.color).toBe('#e8b84a')
    // Green is the colour of up candles, and no line takes it unasked.
    expect(made.styles!['p1']).toBeUndefined()
  })

  it('is made easy to see on the dark ground, in the same hue', () => {
    const made = freshIndicator(script([{ color: '#800080' }, { color: '#0000ff80' }]), [], 'c', find)
    const purple = made.styles!['p0']!.color!
    expect(seen(purple)).toBeGreaterThanOrEqual(3)
    // Still purple: each channel only grows towards white.
    expect([1, 3, 5].every((i) => parseInt(purple.slice(i, i + 2), 16) >= parseInt('#800080'.slice(i, i + 2), 16))).toBe(true)
    // How far a colour can be seen through stays.
    const blue = made.styles!['p1']!.color!
    expect(blue.slice(7)).toBe('80')
    expect(seen(blue.slice(0, 7))).toBeGreaterThanOrEqual(3)
  })

  it('shares its own pane with nothing, but is still made easy to see', () => {
    const made = freshIndicator(script([{ color: '#3790c9' }, { color: '#000080' }], 'separate'), present, 'd', find)
    expect(made.styles!['p0']).toBeUndefined()
    expect(seen(made.styles!['p1']!.color!)).toBeGreaterThanOrEqual(3)
  })

  it('leaves alone a line that changes colour bar by bar, a fully transparent one, and a script with colour settings', () => {
    expect(freshIndicator(script([{ color: '#3790c9', tint: 'bar' }]), present, 'e', find).styles).toBeUndefined()
    expect(freshIndicator(script([{ color: '#3790c900' }]), present, 'f', find).styles).toBeUndefined()
    const coloured = meta({
      id: 'script:y',
      name: 'Coloured',
      short: 'Coloured',
      group: 'script',
      pane: 'overlay',
      params: [{ id: 'col', name: 'Colour', type: 'color', default: '#3790c9' }],
      outputs: [{ id: 'p0', name: 'p0', plot: 'line', color: '#3790c9' }],
    })
    expect(freshIndicator(coloured, present, 'g', find).styles).toBeUndefined()
  })

  it('keeps the see-through part of a colour it moves', () => {
    const made = freshIndicator(script([{ color: '#3790c980' }]), present, 'h', find)
    expect(made.styles!['p0']!.color).toBe('#e8b84a80')
  })
})

describe('colours saved before the palette changed', () => {
  it('follow to the new palette, and others stay', () => {
    const got = migrateIndicators(
      [{ id: 'a', kind: 'ema', styles: { ma: { color: '#6AA9E9' }, band: { color: '#58c0b480' }, own: { color: '#123456' } } }],
      id,
    )
    expect(got[0]!.styles).toEqual({ ma: { color: '#3790c9' }, band: { color: '#49d6f680' }, own: { color: '#123456' } })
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
