import { describe, expect, it } from 'vitest'
import { isCode, linksIn, wantedIn } from '../src/lib/links'

const A = 'https://www.tradingview.com/script/AbCd1234-Some-Name/'
const B = 'https://de.tradingview.com/script/EfGh5678'

describe('links in a pasted text', () => {
  it('finds one, several, and each only once', () => {
    expect(linksIn(A)).toEqual([A])
    expect(linksIn(`${A}\n${B}\n\n${A}`)).toEqual([A, B])
    expect(linksIn(`Look at this: ${A}, or <${B}>`)).toEqual([A, B])
    expect(linksIn('tradingview.com/script/AbCd1234')).toEqual(['tradingview.com/script/AbCd1234'])
  })
  it('separates links that lost their line breaks', () => {
    expect(linksIn(B + A)).toEqual([B, A])
  })
  it('leaves everything else to the search', () => {
    for (const text of ['', 'supertrend', 'https://example.com/script/AbCd1234', 'https://www.tradingview.com/chart/', 'https://nottradingview.com/script/AbCd1234'])
      expect(linksIn(text)).toEqual([])
  })
})

it('takes the other lines of a list as names', () => {
  expect(wantedIn(`${A}\nBBTrend\n${B}\n\nAuto fib retracement\n`)).toEqual([{ link: A }, { link: B }, { name: 'BBTrend' }, { name: 'Auto fib retracement' }])
  expect(wantedIn('BBTrend\r\nSupertrend')).toEqual([{ name: 'BBTrend' }, { name: 'Supertrend' }])
  // One name is a search, and words around one link are only words.
  expect(wantedIn('BBTrend')).toEqual([])
  expect(wantedIn(`Look at this one:\n${A}`)).toEqual([{ link: A }])
})

it('knows code from a name', () => {
  expect(isCode('//@version=5\nindicator("A")')).toBe(true)
  expect(isCode('// mine\nstudy(title="A")')).toBe(true)
  expect(isCode('RSI strategy (long only)')).toBe(false)
  expect(isCode('strategy tester')).toBe(false)
})
