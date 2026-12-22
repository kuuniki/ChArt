import { describe, expect, it } from 'vitest'
import { posToTime, shiftTime, timeToPos } from '../../src/draw/axis'
import { clipLine, simplify } from '../../src/draw/geometry'
import { pick, place, Positions, type Camera } from '../../src/draw/scene'
import { emptyDoc, MAX_BYTES, parseDoc, parseDocText } from '../../src/draw/schema'
import { DrawingStore } from '../../src/draw/store'
import { FIB_LEVELS, TOOLS } from '../../src/draw/tools'
import { KINDS, type BarLike, type Drawing, type Kind, type Point } from '../../src/draw/types'

const H = 3600
const START = 1_700_006_400
const run = (size: number, n: number, from = START): BarLike[] =>
  Array.from({ length: n }, (_, i) => [from + i * size, 100, 110, 90, 105, 1] as const)

const make = (kind: Kind, points: Point[], extra: Partial<Drawing> = {}): Drawing => ({
  id: `d-${kind}`,
  kind,
  points,
  style: { color: '#6fb1e0', width: 2, line: 'solid' },
  text: kind === 'text' ? 'Hi' : '',
  locked: false,
  hidden: false,
  ...extra,
})
const at = (bar: number, price: number): Point => ({ time: START + bar * H, price })
const three = [at(2, 100), at(8, 120), at(8, 90)]
const pointsFor = (kind: Kind): Point[] => {
  const n = TOOLS[kind].clicks
  return n === 1 && kind !== 'long' && kind !== 'short' ? three.slice(0, 1) : n === 2 || n === 'free' ? three.slice(0, 2) : three
}
const all = KINDS.map((k) => make(k, pointsFor(k)))

const camera = (bars = run(H, 50), tf = H): Camera => ({
  w: 500, h: 400, x0: 5, spacing: 10, tf, bars,
  barsKey: `${bars.length}|${bars[0]?.[0]}|${tf}`,
  y: (p) => 400 - p * 2,
  price: (v) => v.toFixed(2),
  textWidth: (s, size) => s.length * size * 0.5,
})

describe('time axis', () => {
  const bars = run(4 * H, 10)
  it('puts a time on the bar that contains it', () => {
    expect(timeToPos(bars, 4 * H, START + 8 * H, true)).toBe(2)
    expect(timeToPos(bars, 4 * H, START + 11.9 * H, true)).toBe(2)
    expect(timeToPos(bars, 4 * H, START + 9 * H, false)).toBeCloseTo(2.25)
  })
  it('continues before the first bar and after the last', () => {
    expect(timeToPos(bars, 4 * H, START - 1, true)).toBe(-1)
    expect(timeToPos(bars, 4 * H, START - 8 * H, true)).toBe(-2)
    expect(timeToPos(bars, 4 * H, START + 9 * 4 * H + 3 * H, true)).toBe(9)
    expect(timeToPos(bars, 4 * H, START + 14 * 4 * H, true)).toBe(14)
  })
  it('lands between bars where data is missing', () => {
    const gap = [...run(H, 3), ...run(H, 3, START + 12 * H)]
    expect(timeToPos(gap, H, START + 2.5 * H, true)).toBe(2)
    expect(timeToPos(gap, H, START + 7 * H, true)).toBeCloseTo(2.5)
  })
  it('gives the same bar after older history arrives', () => {
    const t = START - 5 * H
    const before = timeToPos(run(H, 20), H, t, true)
    expect(timeToPos(run(H, 120, START - 100 * H), H, t, true) - 100).toBe(before)
  })
  it('is reversible, including the weekly timeframe', () => {
    for (const size of [900, H, 86400, 604800]) {
      const b = run(size, 30, Math.floor((START - 345600) / 604800) * 604800 + 345600)
      for (const pos of [-40, -1, 0, 7, 29, 30, 75]) expect(timeToPos(b, size, posToTime(b, size, pos), true)).toBe(pos)
    }
  })
  it('keeps the finer position when moved on a coarse chart', () => {
    const t = START + 4 * H + 900
    expect(shiftTime(bars, 4 * H, t, 2, true)).toBe(t + 8 * H)
    expect(shiftTime(bars, 4 * H, shiftTime(bars, 4 * H, t, 30, true), -30, true)).toBe(t)
  })
})

describe('geometry', () => {
  const box = { x0: 0, y0: 0, x1: 100, y1: 100 }
  it('clips segments, rays and lines', () => {
    expect(clipLine({ x: 10, y: 10 }, { x: 20, y: 20 }, box, false, true)![1]).toEqual({ x: 100, y: 100 })
    expect(clipLine({ x: 10, y: 10 }, { x: 20, y: 20 }, box, true, false)![0]).toEqual({ x: 0, y: 0 })
    expect(clipLine({ x: 110, y: 10 }, { x: 120, y: 20 }, box, false, true)).toBeNull()
    expect(clipLine({ x: 200, y: 50 }, { x: 150, y: 50 }, box, false, true)![1]!.x).toBe(0)
  })
  it('simplifies a stroke but keeps its corners', () => {
    const pts = [...Array(50)].map((_, i) => ({ x: i, y: i < 25 ? 0 : i - 25 }))
    const keep = simplify(pts, 0.5)
    expect(keep.length).toBeLessThan(6)
    expect(keep.some((i) => Math.abs(i - 25) <= 1)).toBe(true)
  })
})

describe('scene', () => {
  it('places every kind and finds it under the pointer', () => {
    for (const d of all) {
      const p = place(d, new Positions(), camera())
      expect(p, d.kind).not.toBeNull()
      const line = p!.shapes.find((s) => s.t === 'line')
      const spot = line?.t === 'line' ? line.pts[0]! : { x: p!.box.x0 + 3, y: p!.box.y0 + 3 }
      expect(pick([p!], spot, 6)?.drawing.id, d.kind).toBe(d.id)
      expect(pick([p!], { x: spot.x, y: -4000 }, 6), d.kind).toBeNull()
    }
  })
  it('skips what is off screen', () => {
    const far = make('trend', [at(500, 100), at(600, 100)])
    expect(place(far, new Positions(), camera())).toBeNull()
    expect(place(make('ray', [at(-500, 100), at(-499, 100)]), new Positions(), camera())).not.toBeNull()
    expect(place(make('rect', [at(1, 900), at(5, 950)]), new Positions(), camera())).toBeNull()
  })
  it('puts Fibonacci levels at the right prices', () => {
    const p = place(make('fib', [at(2, 100), at(8, 200)]), new Positions(), { ...camera(), h: 1000, y: (v) => v })!
    const ys = p.shapes.flatMap((s) => (s.t === 'line' && s.look === 'solid' ? [s.pts[0]!.y] : []))
    ys.forEach((y, i) => expect(y).toBeCloseTo(200 - 100 * FIB_LEVELS[i]!))
    const e = place(make('fibext', [at(1, 100), at(3, 150), at(5, 120)]), new Positions(), { ...camera(), h: 1000, y: (v) => v })!
    const text = e.shapes.flatMap((s) => (s.t === 'label' ? s.lines : []))
    expect(text).toContain('1.618  200.90')
  })
  it('states risk to reward and measures', () => {
    const say = (d: Drawing) => place(d, new Positions(), camera())!.shapes.flatMap((s) => (s.t === 'label' ? s.lines : [])).join(' ')
    expect(say(make('long', [at(2, 100), at(8, 130), at(8, 90)]))).toContain('R:R 3.00')
    expect(say(make('short', [at(2, 100), at(8, 85), at(8, 110)]))).toContain('R:R 1.50')
    expect(say(make('measure', [at(2, 100), at(8, 90)]))).toMatch(/−10\.00 \(−10\.00%\).*6 bars, 6h/)
  })
  it('keeps the entry between target and stop', () => {
    const pts = [at(2, 100), at(8, 130), at(8, 90)]
    expect(TOOLS.long.drag(pts, 1, at(2, 50))[1]!.price).toBe(100)
    expect(TOOLS.long.drag(pts, 0, at(2, 500))[0]!.price).toBe(130)
    expect(TOOLS.long.drag(pts, 3, at(20, 1)).map((p) => p.time)).toEqual([at(2, 0).time, at(20, 0).time, at(20, 0).time])
    const short = [at(2, 100), at(8, 80), at(8, 110)]
    expect(TOOLS.short.drag(short, 1, at(2, 150))[1]!.price).toBe(100)
    expect(TOOLS.short.drag(short, 0, at(2, 1))[0]!.price).toBe(80)
  })
  it('lays out 200 drawings quickly', () => {
    const cam = camera(run(H, 5000))
    const many = Array.from({ length: 200 }, (_, i) => ({ ...all[i % all.length]!, id: `m${i}` }))
    const positions = new Positions()
    const t = performance.now()
    for (let i = 0; i < 50; i++) for (const d of many) place(d, positions, { ...cam, x0: i })
    expect((performance.now() - t) / 50).toBeLessThan(4)
  })
})

describe('document', () => {
  const doc = { ...emptyDoc('demo:X'), drawings: all }
  it('survives a round trip', () => {
    expect(parseDocText(JSON.stringify(doc), 'demo:X')).toEqual({ ok: true, doc })
  })
  it('drops unknown fields', () => {
    const r = parseDoc({ ...doc, drawings: [{ ...all[0], onload: 'x', __proto__: { evil: 1 } }] })
    expect(r.ok && Object.keys(r.doc.drawings[0]!)).toEqual(['id', 'kind', 'points', 'style', 'text', 'locked', 'hidden'])
  })
  const bad: [string, unknown][] = [
    ['null', null],
    ['a list', []],
    ['a newer version', { ...doc, version: 2 }],
    ['another symbol', { ...doc, symbol: 'demo:Y' }],
    ['no list', { ...doc, drawings: {} }],
    ['twin ids', { ...doc, drawings: [all[0], all[0]] }],
    ['too many', { ...doc, drawings: Array.from({ length: 501 }, (_, i) => ({ ...all[0], id: `x${i}` })) }],
  ]
  const patches: [string, object][] = [
    ['unknown kind', { kind: 'constructor' }],
    ['bad id', { id: '<img>' }],
    ['missing point', { points: [at(1, 1)] }],
    ['NaN price', { points: [at(1, NaN), at(2, 2)] }],
    ['text price', { points: [{ time: 1, price: '2' }, at(2, 2)] }],
    ['endless time', { points: [{ time: Infinity, price: 2 }, at(2, 2)] }],
    ['css colour', { style: { color: 'url(//x)', width: 2, line: 'solid' } }],
    ['bad width', { style: { color: '#ffffff', width: 9, line: 'solid' } }],
    ['bad line', { style: { color: '#ffffff', width: 1, line: 'wavy' } }],
    ['long text', { text: 'x'.repeat(501) }],
    ['bad flag', { locked: 1 }],
  ]
  it.each([...bad, ...patches.map(([n, p]): [string, unknown] => [n, { ...doc, drawings: [{ ...all[0], ...p }] }])])('rejects %s', (_, x) => {
    expect(parseDoc(x, 'demo:X').ok).toBe(false)
  })
  it('rejects text that is not JSON', () => expect(parseDocText('{').ok).toBe(false))
})

describe('store', () => {
  const a = make('trend', [at(1, 1), at(2, 2)])
  it('undoes and redoes', () => {
    const s = new DrawingStore('demo:X')
    s.add(a)
    s.update(a.id, { locked: true })
    s.undo()
    expect(s.get(a.id)!.locked).toBe(false)
    s.undo()
    expect(s.drawings).toEqual([])
    s.redo()
    s.redo()
    expect(s.get(a.id)!.locked).toBe(true)
    s.undo()
    s.remove(a.id)
    expect(s.canRedo).toBe(false)
  })
  it('makes one undo step of a drag and never saves half of it', () => {
    const s = new DrawingStore('demo:X')
    s.add(a)
    const seen: string[] = []
    s.subscribe((c) => seen.push(c.reason))
    for (let i = 3; i < 9; i++) s.preview({ ...a, points: [at(i, 1), at(2, 2)] })
    expect(s.toDoc().drawings[0]).toBe(a)
    s.settle()
    expect(seen.filter((r) => r === 'edit')).toHaveLength(1)
    s.undo()
    expect(s.get(a.id)).toBe(a)
    s.preview({ ...a, locked: true })
    s.revert()
    expect(s.get(a.id)).toBe(a)
  })
  it('joins quick edits of the same field', () => {
    const s = new DrawingStore('demo:X')
    s.add(a)
    for (const text of ['a', 'ab', 'abc']) s.update(a.id, { text }, 'text')
    s.undo()
    expect(s.get(a.id)!.text).toBe('')
  })
  it('ignores the echo of its own save and takes real changes', () => {
    const s = new DrawingStore('demo:X')
    s.add(a)
    s.load(JSON.parse(JSON.stringify(s.toDoc())))
    expect(s.canUndo).toBe(true)
    s.load(emptyDoc('demo:X'))
    expect(s.drawings).toHaveLength(0)
    expect(s.canUndo).toBe(false)
    expect(() => s.load(emptyDoc('demo:Y'))).toThrow()
  })
  it('stops before the server would refuse the size', () => {
    const s = new DrawingStore('demo:X')
    const points = Array.from({ length: 300 }, (_, i) => at(i, 12345.678912 + i))
    let n = 0
    while (n < 500 && s.add(make('brush', points, { id: `b${n}` }))) n++
    expect(n).toBeGreaterThan(5)
    expect(new TextEncoder().encode(JSON.stringify(s.toDoc())).length).toBeLessThanOrEqual(MAX_BYTES)
    s.remove('b0')
    expect(s.drawings).toHaveLength(n - 1)
  })
})
