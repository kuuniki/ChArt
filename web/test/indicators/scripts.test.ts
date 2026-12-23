import { readFileSync, readdirSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { IndicatorEngine } from '../../src/indicators/wasm'
import type { About, Code, Extras, Meta } from '../../src/indicators/types'
import type { BarTuple } from '../../src/lib/types'

/** Scripts through the WebAssembly build: the page and the alerts on the NAS must agree. */
const crates = new URL('../../../crates/', import.meta.url)
const folder = new URL('script/tests/', crates)
const module = await WebAssembly.compile(readFileSync(new URL('../../src/indicators/scripts.wasm', import.meta.url)))
const engineFor = async () => new IndicatorEngine(await WebAssembly.instantiate(module, {}))
const bars = readFileSync(new URL('indicators/tests/bars.csv', crates), 'utf8')
  .trim()
  .split('\n')
  .map((line) => line.split(',').map(Number) as unknown as BarTuple)
const about: About = { ticker: 'AAABBB', exchange: 'Made up', kind: 'crypto', name: 'A to B', currency: 'BBB', base: 'AAA', tick: 0.01 }
const code = (source: string, libraries: Record<string, string> = {}): Code => ({
  id: 'script:1', name: 'Test', author: 'tester', link: '', source, libraries,
})

async function ready(c: Code): Promise<{ engine: IndicatorEngine; meta: Meta }> {
  const engine = await engineFor()
  const learned = engine.learn(c)
  if (!('meta' in learned)) throw new Error(`line ${learned.line}: ${learned.problem}`)
  return { engine, meta: learned.meta }
}

const NOW = bars.at(-1)![0] + 60
const run = (engine: IndicatorEngine, meta: Meta, to: number, part = bars.length) => {
  const handle = engine.create(meta.id, {}, 3600, 'always', about)
  engine.begin(handle, bars.slice(0, to), NOW)
  while (engine.advance(handle, part) > 0);
  return { handle, all: engine.result(handle, to, meta.outputs.length)! }
}

describe('scripts', () => {
  const library = readFileSync(new URL('libraries/tools.pine', folder), 'utf8')
  const files = readdirSync(new URL('scripts/', folder)).filter((f) => f.endsWith('.pine'))

  it.each(files)('%s gives the same in one go, in parts and live', async (file) => {
    const { engine, meta } = await ready(code(readFileSync(new URL(`scripts/${file}`, folder), 'utf8'), { 'tester/tools/2': library }))
    const n = meta.outputs.length
    const whole = run(engine, meta, bars.length)
    const extras = engine.extras(whole.handle)
    expect(extras.error).toBeNull()
    const parts = run(engine, meta, bars.length, 7)
    expect(parts.all).toEqual(whole.all)
    expect(engine.extras(parts.handle)).toEqual(extras)

    const from = bars.length - 30
    const live = run(engine, meta, from)
    const got = Array.from({ length: n }, (_, k) => Array.from(live.all.subarray(k * from, (k + 1) * from)))
    for (const [i, [t, o, h, l, c, v]] of bars.entries()) {
      if (i < from) continue
      for (const b of [[t, o, o, o, o, 0], [t, o, h, Math.min(o, c), h, v / 2], [t, o, h, l, c, v]] as BarTuple[]) {
        const { row, closed } = engine.update(live.handle, b, n, NOW)!
        got.forEach((col, k) => {
          col[i] = row[k]!
          if (closed) col[i - 1] = closed[k]!
        })
      }
    }
    got.forEach((col, k) => {
      expect(col, meta.outputs[k]!.id).toEqual(Array.from(whole.all.subarray(k * bars.length, (k + 1) * bars.length)))
    })
    expect(engine.extras(live.handle)).toEqual(extras)
  })

  it('says on which line a script stops making sense', async () => {
    const engine = await engineFor()
    expect(engine.learn(code('//@version=5\nindicator("x")\nplot(clsoe)\n'))).toMatchObject({ line: 3, problem: expect.stringContaining('clsoe') })
  })

  it('stops one that never ends, and goes on with the next', async () => {
    const { engine, meta } = await ready(code('//@version=5\nindicator("x")\nn = 0\nwhile true\n    n += 1\nplot(n)\n'))
    const { handle } = run(engine, meta, 50)
    expect(engine.extras(handle).error).toMatch(/too much work/)
    const again = await ready(code('//@version=5\nindicator("x")\nplot(close)\n'))
    expect(run(again.engine, again.meta, 50).all[49]).toBe(bars[49]![4])
  })

  it('goes deep without breaking the engine', async () => {
    const deep = `//@version=5\nindicator("x")\nf(n) =>\n    n\nplot(${'f('.repeat(60)}close${')'.repeat(60)})\n`
    const { engine, meta } = await ready(code(deep))
    expect(run(engine, meta, 50).all[49]).toBe(bars[49]![4])
    const tooDeep = `//@version=5\nindicator("x")\nplot(${'('.repeat(5000)}close${')'.repeat(5000)})\n`
    const engine2 = await engineFor()
    expect('problem' in engine2.learn(code(tooDeep))).toBe(true)
  })

  it('leaves drawings where the page can find them', async () => {
    const source = readFileSync(new URL('scripts/drawings.pine', folder), 'utf8')
    const { engine, meta } = await ready(code(source))
    const extras: Extras = engine.extras(run(engine, meta, bars.length).handle)
    expect(extras.shapes.length).toBeGreaterThan(0)
    const known = new Set(meta.outputs.map((o) => o.id))
    for (const s of extras.shapes) expect(known.has(s.output), s.output).toBe(true)
  })
})
