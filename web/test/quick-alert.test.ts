import { describe, expect, it } from 'vitest'
import { awayFrom, closeness, stepOf } from '../src/alerts/draft'

describe('the quick alert', () => {
  it('steps by a round figure that fits the price', () => {
    expect(stepOf(52_181, 0.01)).toBe(50)
    expect(stepOf(2_500, 0.01)).toBe(2)
    expect(stepOf(0.0747, 0.00001)).toBeCloseTo(0.0001)
    expect(stepOf(1.2085, 0.01)).toBe(0.01)
  })

  it('says how far a level is, and how close', () => {
    expect(awayFrom(102.4, 100)).toBe('2.4% above the price now')
    expect(awayFrom(95.5, 100)).toBe('4.5% below the price now')
    expect(awayFrom(100.01, 100)).toBe('at the price now')
    expect(awayFrom(5, 0)).toBe('')
    expect(closeness(105, 100)).toBeCloseTo(0.5)
    expect(closeness(150, 100)).toBe(0)
    expect(closeness(100, 100)).toBe(1)
  })
})
