import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { IndicatorEngine } from '../../src/indicators/wasm'
import type { BarTuple } from '../../src/lib/types'

/**
 * The same files the Rust tests use, run through the WebAssembly build. The phone, the PC and the
 * alerts on the NAS must show the same numbers.
 */
const root = new URL('../../../crates/indicators/tests/', import.meta.url)
const { instance } = await WebAssembly.instantiate(
  readFileSync(new URL('../../src/indicators/indicators.wasm', import.meta.url)),
)
const engine = new IndicatorEngine(instance)
const registry = engine.registry().indicators
const outputs = (id: string) => registry.find((m) => m.id === id)!.outputs.length

interface Series {
  name: string
  tf: number
  at: number[]
  bars: (number | null)[][]
  checks: [string, Record<string, unknown>, (number | null)[][]][]
}

const near = (a: number, b: number) =>
  (Number.isNaN(a) && Number.isNaN(b)) || Math.abs(a - b) <= 1e-9 * Math.max(1, Math.abs(a), Math.abs(b))

describe('values', () => {
  const reference = JSON.parse(readFileSync(new URL('reference.json', root), 'utf8')) as Series[]

  it.each(reference)('match the written formulas: $name', ({ tf, at, bars, checks }) => {
    const rows = bars.map((b) => b.map((x) => x ?? NaN) as unknown as BarTuple)
    const wrong: string[] = []
    for (const [id, settings, want] of checks) {
      const n = outputs(id)
      const handle = engine.create(id, settings, tf)
      const got = engine.compute(handle, rows, n)!
      engine.release(handle)
      at.forEach((bar, i) => {
        for (let k = 0; k < n; k++) {
          const a = got[k * rows.length + bar]!
          const b = want[i]![k] ?? NaN
          if (!near(a, b)) wrong.push(`${id} ${JSON.stringify(settings)} [${k}][${bar}]: ${a} is not ${b}`)
        }
      })
    }
    expect(wrong).toEqual([])
  })

  it('stay equal when bars arrive one trade at a time', () => {
    const bars = readFileSync(new URL('bars.csv', root), 'utf8')
      .trim()
      .split('\n')
      .map((line) => line.split(',').map(Number) as unknown as BarTuple)
    const start = bars.length - 40
    for (const meta of registry) {
      const n = meta.outputs.length
      const live = engine.create(meta.id, {}, 3600)
      engine.compute(live, bars.slice(0, start), n)
      let last: Float64Array | null = null
      for (const [t, o, h, l, c, v] of bars.slice(start)) {
        engine.update(live, [t, o, o, o, o, 0], n)
        engine.update(live, [t, o, h, Math.min(o, c), h, v / 2], n)
        last = engine.update(live, [t, o, h, l, c, v], n)!.row
      }
      const whole = engine.create(meta.id, {}, 3600)
      const all = engine.compute(whole, bars, n)!
      for (let k = 0; k < n; k++) {
        const [a, b] = [last![k]!, all[k * bars.length + bars.length - 1]!]
        expect(near(a, b), `${meta.id} [${k}]: ${a} is not ${b}`).toBe(true)
      }
      engine.release(live)
      engine.release(whole)
    }
  })
})

describe('the engine', () => {
  it('explains a setting it cannot use', () => {
    expect(() => engine.create('ema', { length: 0 }, 60)).toThrow(/length/i)
    expect(() => engine.create('nothing', {}, 60)).toThrow(/nothing/)
  })

  it('asks for everything again when a bar is older than the last one', () => {
    const handle = engine.create('sma', { length: 1 }, 60)
    engine.compute(handle, [[60, 1, 1, 1, 1, 1], [120, 2, 2, 2, 2, 1]], 1)
    expect(engine.update(handle, [60, 5, 5, 5, 5, 1], 1)).toBeNull()
    expect(engine.update(handle, [120, 3, 3, 3, 3, 1], 1)!.row[0]).toBe(3)
    engine.release(handle)
  })
})
