import { describe, expect, it } from 'vitest'
import { asked, marketIn, matches, sought, together } from '../src/lib/commands'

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
    expect(marketIn('add eth to watchlist')).toBe('eth')
  })

  it('keeps what a sentence asks for, however the market is named', () => {
    expect(asked('new alert on', 'alert on bitcoin')).toBe(true)
    expect(asked('open', 'alert on bitcoin')).toBe(false)
    expect(asked('open', 'open bitcoin')).toBe(true)
    expect(asked('add to watch', 'watch btcusd')).toBe(true)
    expect(asked('add to watch', 'add eth to watchlist')).toBe(true)
    expect(asked('remove from', 'remove eth from watchlist')).toBe(true)
    expect(asked('remove from', 'watch eth')).toBe(false)
    expect(asked('compare with', 'bitcoin')).toBe(true)
  })

  it('finds a market by ticker or name', () => {
    const sol = { base: 'SOL', quote: 'USD', name: 'Solana' }
    for (const typed of ['sol', 'solusd', 'SOL/USD', 'solana']) expect(sought(sol, typed)).toBe(true)
    expect(sought(sol, 'usd')).toBe(false)
    expect(sought(sol, ' ')).toBe(false)
  })
})
