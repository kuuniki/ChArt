import { expect, it } from 'vitest'
import { migrateSets, withSet } from '../src/indicators/sets'

const chart = (kind: string) => ({ indicators: [{ id: 'a', kind, settings: { length: 9 } }], split: { a: 0.3 }, volume: false })

it('saves what a chart shows, and replaces a set of the same name', () => {
  const now = chart('ema')
  const one = withSet(migrateSets(null), 'Swing', now)
  expect(one.sets).toMatchObject([{ name: 'Swing', indicators: now.indicators, split: { a: 0.3 }, volume: false }])
  // The chart goes its own way afterwards.
  now.indicators[0]!.settings.length = 50
  expect(one.sets[0]!.indicators[0]!.settings).toEqual({ length: 9 })
  const two = withSet(withSet(one, 'Day', chart('rsi')), 'swing', chart('macd'))
  expect(two.sets.map((s) => [s.name, s.indicators[0]!.kind])).toEqual([
    ['Day', 'rsi'],
    ['swing', 'macd'],
  ])
  expect(two.sets[1]!.id).toBe(one.sets[0]!.id)
})

it('reads what was saved, without what it cannot use', () => {
  const good = withSet(migrateSets(null), 'Swing', chart('ema'))
  expect(migrateSets(structuredClone(good))).toMatchObject({ v: 1, sets: [{ name: 'Swing', volume: false }] })
  const odd = migrateSets({ v: 2, sets: [null, { id: 'x' }, { id: 'y', name: 'Y', indicators: 'none', split: { a: -1 }, later: 1 }, { id: 'y', name: 'Twice' }] })
  expect(odd).toMatchObject({ v: 2, sets: [{ id: 'y', name: 'Y', indicators: [], split: {}, volume: true, later: 1 }] })
  expect(odd.sets).toHaveLength(1)
})
