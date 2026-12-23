import { describe, expect, it } from 'vitest'
import { barClock } from '../src/lib/sessions'
import type { Session } from '../src/lib/types'

const t = (iso: string) => Date.parse(iso) / 1000
const HOUR = 3600
// Christmas 2026 in New York: a short Thursday, a holiday, a weekend.
const day = (date: string, close = '21:00'): Session => [
  t(`${date}T00:00:00Z`),
  t(`${date}T14:30:00Z`),
  t(`${date}T${close}:00Z`),
]
const stocks = [day('2026-12-21'), day('2026-12-22'), day('2026-12-23'), day('2026-12-24', '18:00'), day('2026-12-28')]

describe('time until a bar closes', () => {
  it('counts to the next full step around the clock', () => {
    expect(barClock(t('2026-12-23T10:20:00Z'), '4h', null)).toEqual({ end: t('2026-12-23T12:00:00Z'), size: 4 * HOUR })
    expect(barClock(t('2026-12-23T10:20:00Z'), '1W', null)).toMatchObject({ end: t('2026-12-28T00:00:00Z') })
  })
  it('counts stock bars from the opening bell and stops at the closing one', () => {
    const at = (iso: string, tf: '1h' | '4h' | '1D') => barClock(t(iso), tf, stocks)
    expect(at('2026-12-23T15:00:00Z', '1h')).toEqual({ end: t('2026-12-23T15:30:00Z'), size: HOUR })
    expect(at('2026-12-23T20:45:00Z', '1h')).toEqual({ end: t('2026-12-23T21:00:00Z'), size: HOUR / 2 })
    expect(at('2026-12-24T15:00:00Z', '4h')).toEqual({ end: t('2026-12-24T18:00:00Z'), size: 3.5 * HOUR })
    expect(at('2026-12-24T15:00:00Z', '1D')).toEqual({ end: t('2026-12-24T18:00:00Z'), size: 3.5 * HOUR })
  })
  it('says when a closed market opens again', () => {
    expect(barClock(t('2026-12-23T03:00:00Z'), '1D', stocks)).toEqual({ opens: t('2026-12-23T14:30:00Z') })
    expect(barClock(t('2026-12-25T15:00:00Z'), '5m', stocks)).toEqual({ opens: t('2026-12-28T14:30:00Z') })
    expect(barClock(t('2027-02-01T15:00:00Z'), '5m', stocks)).toEqual({ opens: null })
  })
  it('keeps a week open overnight but not over the weekend', () => {
    const end = t('2026-12-24T18:00:00Z')
    expect(barClock(t('2026-12-23T03:00:00Z'), '1W', stocks)).toEqual({ end, size: end - stocks[0]![1] })
    expect(barClock(t('2026-12-26T03:00:00Z'), '1W', stocks)).toEqual({ opens: t('2026-12-28T14:30:00Z') })
  })
})
