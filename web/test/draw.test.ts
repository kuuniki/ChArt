import { describe, expect, it } from 'vitest'
import { posToTime, shiftTime, timeToPos } from '../src/draw/axis'
import { clipLine, simplify } from '../src/draw/geometry'
import { pick, place, posOf, Positions, type Camera } from '../src/draw/scene'
import { MAX_BYTES, readDrawing } from '../src/draw/schema'
import { DrawingStore } from '../src/draw/store'
import { FIB_EXTENSION_LEVELS, FIB_LEVELS, RAINBOW_LEVELS, TOOLS } from '../src/draw/tools'
import { forexDay, nyOffset } from '../src/lib/newyork'
import { KINDS, type BarLike, type Drawing, type Kind, type Point } from '../src/draw/types'

const H = 3600
const START = 1_700_006_400
const run = (size: number, n: number, from = START): BarLike[] =>
  Array.from({ length: n }, (_, i) => [from + i * size, 100, 110, 90, 105, 1] as const)

const make = (kind: Kind, points: Point[], extra: Partial<Drawing> = {}): Drawing => ({
  id: `d-${kind}`,
  kind,
  points,
  style: { color: '#3790c9', width: 2, line: 'solid' },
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
  align: (t) => t,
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
  it('gives each Fibonacci level its own colour until one colour is chosen', () => {
    const lines = (style: Partial<Drawing['style']>, kind: 'fib' | 'fibext' = 'fib') => {
      const points = kind === 'fib' ? [at(2, 100), at(8, 200)] : [at(1, 100), at(3, 150), at(5, 120)]
      const d = make(kind, points)
      const p = place({ ...d, style: { ...d.style, ...style } }, new Positions(), { ...camera(), h: 1000, y: (v) => v })!
      return p.shapes.flatMap((s) => (s.t === 'line' && s.look === 'solid' ? [s.color] : []))
    }
    const many = lines({ many: true })
    expect(many).toHaveLength(FIB_LEVELS.length)
    // Every level has a colour of its own, and they run through the rainbow in order, ends included.
    expect(many).toEqual([...RAINBOW_LEVELS])
    expect(new Set(lines({ many: true }, 'fibext'))).toEqual(new Set(RAINBOW_LEVELS))
    expect(lines({ many: true }, 'fibext')).toHaveLength(FIB_EXTENSION_LEVELS.length)
    // One saved before there was a choice, in a colour that somebody picked, keeps to it.
    expect(new Set(lines({}))).toEqual(new Set(['#3790c9']))
    expect(new Set(lines({ color: '#e5657a' }))).toEqual(new Set(['#e5657a']))
    expect(new Set(lines({ many: false }))).toEqual(new Set(['#3790c9']))
    expect(new Set(lines({ color: '#e5657a', many: true })).size).toBeGreaterThan(1)
  })
  it('names Fibonacci levels at their right end, inside the chart', () => {
    const cam = { ...camera(), h: 1000, y: (v: number) => v }
    const labels = (d: Drawing) => place(d, new Positions(), cam)!.shapes.flatMap((s) => (s.t === 'label' ? [s] : []))
    const inside = labels(make('fib', [at(2, 100), at(8, 200)]))
    expect(inside).toHaveLength(FIB_LEVELS.length)
    const end = cam.x0 + 8 * cam.spacing
    for (const l of inside) {
      expect(l.h).toBe('right')
      expect(l.box.x1).toBeLessThanOrEqual(end)
      expect(l.box.x1).toBeGreaterThan(end - 6)
    }
    // A tool that runs off the right edge still says what its levels are.
    for (const l of labels(make('fib', [at(2, 100), at(200, 200)]))) expect(l.box.x1).toBeLessThanOrEqual(cam.w)
  })
  it('states risk to reward and measures', () => {
    const say = (d: Drawing) => place(d, new Positions(), camera())!.shapes.flatMap((s) => (s.t === 'label' ? s.lines : [])).join(' ')
    expect(say(make('long', [at(2, 100), at(8, 130), at(8, 90)]))).toContain('R:R 3.00')
    expect(say(make('short', [at(2, 100), at(8, 85), at(8, 110)]))).toContain('R:R 1.50')
    expect(say(make('measure', [at(2, 100), at(8, 90)]))).toMatch(/−10\.00 \(−10\.00%\).*6 bars, 6h/)
  })
  it('keeps target and stop outside their boxes, whichever way up the chart is', () => {
    const flipped: Camera = { ...camera(), y: (p) => p * 2 }
    for (const cam of [camera(), flipped]) {
      for (const d of [make('long', [at(2, 100), at(8, 130), at(8, 90)]), make('short', [at(2, 100), at(8, 85), at(8, 110)])]) {
        const [entry, target, stop] = d.points.map((p) => cam.y(p.price)) as [number, number, number]
        const labels = place(d, new Positions(), cam)!.shapes.flatMap((s) => (s.t === 'label' ? [s] : []))
        for (const [name, y] of [['Target', target], ['Stop', stop]] as const) {
          const l = labels.find((l) => l.lines[0]!.startsWith(name))!
          // The label lies on the far side of its line, seen from the entry.
          expect(Math.sign((l.box.y0 + l.box.y1) / 2 - y)).toBe(Math.sign(y - entry))
        }
      }
    }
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

describe('forex days', () => {
  const t = (iso: string) => Date.parse(iso) / 1000
  it('begin at 17:00 in New York, in summer and winter', () => {
    const day = (iso: string) => new Date(forexDay(t(iso)) * 1000).toISOString().slice(0, 10)
    expect([day('2026-01-15T21:59:00Z'), day('2026-01-15T22:00:00Z')]).toEqual(['2026-01-15', '2026-01-16'])
    expect([day('2026-07-15T20:59:00Z'), day('2026-07-15T21:00:00Z')]).toEqual(['2026-07-15', '2026-07-16'])
    expect([nyOffset(t('2026-03-08T06:59:59Z')), nyOffset(t('2026-03-08T07:00:00Z'))]).toEqual([-5 * H, -4 * H])
    expect([nyOffset(t('2026-11-01T05:59:59Z')), nyOffset(t('2026-11-01T06:00:00Z'))]).toEqual([-4 * H, -5 * H])
  })
  it('put an evening drawing on the daily bar it belongs to', () => {
    const bars = run(24 * H, 10, t('2026-07-13T00:00:00Z'))
    const cam = { ...camera(bars, 24 * H), align: forexDay }
    expect(posOf(cam, t('2026-07-15T20:00:00Z'))).toBe(2)
    expect(posOf(cam, t('2026-07-15T21:00:00Z'))).toBe(3)
    expect(posOf(cam, bars[4]![0])).toBe(4)
  })
})

describe('saved drawings', () => {
  it('survive a round trip, unknown fields included', () => {
    for (const d of all) expect(readDrawing(JSON.parse(JSON.stringify({ ...d, later: 1 })))).toEqual({ ...d, later: 1 })
  })
  it('move from the colours of old to the ones that took their place', () => {
    const read = (kind: Kind, style: object = {}) =>
      readDrawing({ ...all.find((d) => d.kind === kind)!, style: { color: '#6FB1E0', width: 2, line: 'solid', ...style } })!.style
    expect(read('trend')).toEqual({ color: '#3790c9', width: 2, line: 'solid' })
    // A Fibonacci tool in the colour that every drawing started in never had one chosen: a colour for each level.
    expect(read('fib')).toEqual({ color: '#3790c9', width: 2, line: 'solid', many: true })
    expect(read('fibext', { many: false })).toEqual({ color: '#3790c9', width: 2, line: 'solid', many: false })
    // In another colour of old, somebody chose it.
    expect(read('fib', { color: '#f08c4a' })).toEqual({ color: '#c47901', width: 2, line: 'solid' })
    // A colour that was never in the list stays as it is.
    expect(read('trend', { color: '#123456' }).color).toBe('#123456')
    // Reading it again changes nothing more.
    const once = readDrawing({ ...all.find((d) => d.kind === 'fib')!, style: { color: '#6fb1e0', width: 1, line: 'solid' } })!
    expect(readDrawing(once)).toBe(once)
  })
  const patches: [string, object][] = [
    ['unknown kind', { kind: 'constructor' }],
    ['bad id', { id: '<img>' }],
    ['missing point', { points: [at(1, 1)] }],
    ['no price', { points: [at(1, NaN), at(2, 2)] }],
    ['text price', { points: [{ time: 1, price: '2' }, at(2, 2)] }],
    ['endless time', { points: [{ time: Infinity, price: 2 }, at(2, 2)] }],
    ['css colour', { style: { color: 'url(//x)', width: 2, line: 'solid' } }],
    ['bad width', { style: { color: '#ffffff', width: 9, line: 'solid' } }],
    ['bad line', { style: { color: '#ffffff', width: 1, line: 'wavy' } }],
    ['bad choice of colours', { style: { color: '#ffffff', width: 1, line: 'solid', many: 1 } }],
    ['long text', { text: 'x'.repeat(501) }],
    ['bad flag', { locked: 1 }],
  ]
  it.each(patches)('rejects %s', (_, patch) => expect(readDrawing({ ...all[0], ...patch })).toBeNull())
  it('rejects what is not a drawing', () => expect([null, [], 'x', {}].map(readDrawing)).toEqual([null, null, null, null]))
})

describe('store', () => {
  const a = make('trend', [at(1, 1), at(2, 2)])
  it('undoes and redoes', () => {
    const s = new DrawingStore()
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
    const s = new DrawingStore()
    s.add(a)
    const seen: string[] = []
    s.subscribe((c) => seen.push(c.reason))
    for (let i = 3; i < 9; i++) s.preview({ ...a, points: [at(i, 1), at(2, 2)] })
    expect(s.settled[0]).toBe(a)
    s.settle()
    expect(seen.filter((r) => r === 'edit')).toHaveLength(1)
    s.undo()
    expect(s.get(a.id)).toBe(a)
    s.preview({ ...a, locked: true })
    s.revert()
    expect(s.get(a.id)).toBe(a)
  })
  it('brings deleted drawings back', () => {
    const s = new DrawingStore([a, make('hline', [at(1, 1)])])
    const gone = s.drawings
    s.clear()
    s.add(make('ray', [at(1, 1), at(2, 2)]))
    s.putBack(gone)
    expect(s.drawings.map((d) => d.kind)).toEqual(['ray', 'trend', 'hline'])
  })
  it('joins quick edits of the same field', () => {
    const s = new DrawingStore()
    s.add(a)
    for (const text of ['a', 'ab', 'abc']) s.update(a.id, { text }, 'text')
    s.undo()
    expect(s.get(a.id)!.text).toBe('')
  })
  it('ignores the echo of its own save and takes real changes', () => {
    const s = new DrawingStore()
    s.add(a)
    s.load(JSON.parse(JSON.stringify(s.settled)))
    expect(s.canUndo).toBe(true)
    s.load([])
    expect(s.drawings).toHaveLength(0)
    expect(s.canUndo).toBe(false)
  })
  it('stops before the server would refuse the size', () => {
    const s = new DrawingStore()
    const points = Array.from({ length: 300 }, (_, i) => at(i, 12345.678912 + i))
    let n = 0
    while (n < 500 && s.add(make('brush', points, { id: `b${n}` }))) n++
    expect(n).toBeGreaterThan(5)
    expect(new TextEncoder().encode(JSON.stringify(s.settled)).length).toBeLessThanOrEqual(MAX_BYTES)
    s.remove('b0')
    expect(s.drawings).toHaveLength(n - 1)
  })
})
