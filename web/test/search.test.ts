import { describe, expect, it } from 'vitest'
import { bumped, merged, MOST_RECENT, pairsOf } from '../src/lib/search'
import type { SymbolInfo } from '../src/lib/types'

const market = (provider: string, base: string, quote = 'USD', kind = 'crypto'): SymbolInfo => ({
  id: `${provider}:${base}-${quote}`,
  provider,
  base,
  quote,
  name: base,
  tick: 0.01,
  kind,
})

describe('symbol search', () => {
  it('shows each pair once, with its markets in the order found', () => {
    const found = [market('a', 'BTC'), market('a', 'ETH'), market('b', 'BTC'), market('a', 'BTC', 'EUR'), market('c', 'BTC', 'USD', 'etf')]
    const pairs = pairsOf(found)
    expect(pairs.map((p) => [p.base, p.quote, p.markets.map((m) => m.provider)])).toEqual([
      ['BTC', 'USD', ['a', 'b']],
      ['ETH', 'USD', ['a']],
      ['BTC', 'EUR', ['a']],
      // A fund of the same name is another thing.
      ['BTC', '', ['c']],
    ])
  })

  it('remembers the newest choice first, once', () => {
    expect(bumped(['a', 'b'], 'b')).toEqual(['b', 'a'])
    const many = Array.from({ length: 20 }, (_, i) => `${i}`)
    expect(bumped(many, 'x')).toHaveLength(MOST_RECENT)
    expect(bumped(many, 'x')[0]).toBe('x')
  })

  it('brings back what was cleared, behind what was chosen since', () => {
    expect(merged(['c'], ['a', 'b', 'c'])).toEqual(['c', 'a', 'b'])
  })
})
