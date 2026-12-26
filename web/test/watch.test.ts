import { describe, expect, it } from 'vitest'
import { pickSort, rangeAt, sorted, sparkPath, type Sort } from '../src/lib/watch'

describe('sorting a watchlist', () => {
  const list = ['b', 'none', 'a', 'c']
  const change: Record<string, number> = { a: 0.01, b: -0.02, c: 0.05 }
  const by = (sort: Sort) => sorted(list, sort, (s) => s, (s) => change[s] ?? NaN)

  it('keeps the own order, or goes by name or by change, with the unpriced last', () => {
    expect(by({ by: 'own', back: false })).toEqual(list)
    expect(by({ by: 'name', back: false })).toEqual(['a', 'b', 'c', 'none'])
    expect(by({ by: 'change', back: false })).toEqual(['c', 'a', 'b', 'none'])
    expect(by({ by: 'change', back: true })).toEqual(['b', 'a', 'c', 'none'])
  })

  it('turns round when the same key is picked again', () => {
    const once = pickSort({ by: 'own', back: false }, 'change')
    expect(once).toEqual({ by: 'change', back: false })
    expect(pickSort(once, 'change').back).toBe(true)
    expect(pickSort(pickSort(once, 'change'), 'name')).toEqual({ by: 'name', back: false })
    expect(pickSort({ by: 'own', back: false }, 'own').back).toBe(false)
  })
})

describe('the shapes in a row', () => {
  it('places a price in its range', () => {
    expect(rangeAt(15, 10, 20)).toBe(0.5)
    expect(rangeAt(25, 10, 20)).toBe(1)
    expect(rangeAt(10, 10, 10)).toBe(0.5)
  })

  it('draws a line from the first value to the last', () => {
    expect(sparkPath([1, 2], 10, 12)).toBe('M0.0 11.0L10.0 1.0')
    expect(sparkPath([1], 10, 12)).toBe('')
  })
})
