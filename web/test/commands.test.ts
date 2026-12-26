import { describe, expect, it } from 'vitest'
import { marketIn, matches, sought, together } from '../src/lib/commands'

describe('command bar matching', () => {
  it('matches words by their start', () => {
    expect(matches('Change to 4 charts layout', '4 ch')).toBe(true)
    expect(matches('Add indicator', 'ind add')).toBe(true)
    expect(matches('Add indicator', 'dicator')).toBe(false)
  })

  it('prefers words that follow one another', () => {
    expect(together('Change to 4 charts', '4 ch')).toBe(true)
    expect(together('Change to 4 hours bars', '4 ch')).toBe(false)
  })

  it('reads the market out of a sentence', () => {
    expect(marketIn('alert on eth')).toBe('eth')
    expect(marketIn('compare with sol/usd')).toBe('sol usd')
    expect(marketIn('on')).toBe('on')
    expect(marketIn('sol/usd')).toBe('sol/usd')
  })

  it('finds a market by ticker or name', () => {
    const sol = { base: 'SOL', quote: 'USD', name: 'Solana' }
    for (const typed of ['sol', 'solusd', 'SOL/USD', 'solana']) expect(sought(sol, typed)).toBe(true)
    expect(sought(sol, 'usd')).toBe(false)
    expect(sought(sol, ' ')).toBe(false)
  })
})
