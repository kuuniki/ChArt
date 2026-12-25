import { describe, expect, it } from 'vitest'
import { merge3 } from '../src/lib/merge3'
import {
  copyName,
  fillCharts,
  migratePrefs,
  migrateWatchlists,
  migrateWorkspace,
  move,
  newLayout,
  patchChart,
  type Workspace,
} from '../src/lib/workspace'

const SYMS = ['coinbase:BTC-USD', 'coinbase:ETH-USD', 'coinbase:SOL-USD']

describe('reading saved state', () => {
  it('builds a usable workspace from nothing or from rubbish', () => {
    for (const raw of [null, 5, 'x', [], { layouts: 'no' }, { layouts: [] }]) {
      const w = migrateWorkspace(raw, SYMS)
      expect(w.layouts).toHaveLength(1)
      expect(w.layouts[0]!.charts[0]!.symbol).toBe(SYMS[0])
    }
  })
  it('gives two new devices the same starting point', () => {
    expect(migrateWorkspace(null, SYMS)).toEqual(migrateWorkspace(null, SYMS))
  })
  it('repairs bad fields and repeated ids', () => {
    const w = migrateWorkspace(
      {
        layouts: [
          { id: 'a', name: ' ', grid: '5', charts: [{ id: 'c', symbol: 'kraken:BTC/USD', tf: '3m' }, { symbol: 7 }] },
          { id: 'a', name: 'Two', grid: '4', charts: [] },
        ],
      },
      SYMS,
    )
    expect(w.layouts[0]).toMatchObject({ name: 'Layout 1', grid: '1' })
    expect(w.layouts[0]!.charts).toMatchObject([{ symbol: 'kraken:BTC/USD', tf: '1h', log: false }])
    expect(w.layouts[1]!.id).not.toBe('a')
    expect(w.layouts[1]!.charts).toHaveLength(4)
  })
  it('keeps fields a newer version added', () => {
    const w = migrateWorkspace(
      { v: 9, later: 1, layouts: [{ id: 'a', charts: [{ id: 'c', symbol: SYMS[0], tf: '4h', later: [1] }] }] },
      SYMS,
    )
    expect(w).toMatchObject({ v: 9, later: 1, layouts: [{ charts: [{ later: [1] }] }] })
  })
  it('cleans watchlists and preferences', () => {
    const w = migrateWatchlists({ lists: [{ id: 'l', symbols: ['kraken:A/B', 'kraken:A/B', 'bad', 3] }] }, SYMS)
    expect(w.lists[0]).toEqual({ id: 'l', name: 'List 1', symbols: ['kraken:A/B'] })
    expect(migratePrefs({ colors: 'neon', zone: 'utc' })).toEqual({ v: 1, colors: 'garden', zone: 'utc', flipColors: true })
    expect(migratePrefs({ flipColors: false }).flipColors).toBe(false)
  })
  it('keeps a chart the way up that it was left', () => {
    const charts = [{ symbol: SYMS[0], flip: true }, { symbol: SYMS[1], flip: 'yes' }, { symbol: SYMS[2] }]
    const w = migrateWorkspace({ layouts: [{ id: 'a', grid: '3', charts }] }, SYMS)
    expect(w.layouts[0]!.charts.map((c) => c.flip)).toEqual([true, false, false])
  })
})

describe('layouts', () => {
  it('keeps hidden charts when the grid shrinks', () => {
    const four = fillCharts({ ...newLayout('A', SYMS), grid: '4' }, SYMS)
    const one = fillCharts({ ...four, grid: '1' }, SYMS)
    expect(one.charts).toEqual(four.charts)
    expect(new Set(four.charts.map((c) => c.id)).size).toBe(4)
  })
  it('changes linked charts together but leaves hidden ones alone', () => {
    const four = fillCharts({ ...newLayout('A', SYMS), grid: '4' }, SYMS)
    const two = { ...four, grid: '2h' as const, link: { symbol: true, tf: false, crosshair: true } }
    const next = patchChart(two, two.charts[0]!.id, { symbol: 'kraken:X/USD', tf: '5m' })
    expect(next.charts.map((c) => c.symbol)).toEqual(['kraken:X/USD', 'kraken:X/USD', SYMS[2], SYMS[0]])
    expect(next.charts.map((c) => c.tf)).toEqual(['5m', '1h', '1h', '1h'])
  })
  it('names copies and moves items', () => {
    expect(copyName('Swing copy', ['Swing', 'Swing copy'])).toBe('Swing copy 2')
    expect(move(['a', 'b', 'c'], 0, 2)).toEqual(['b', 'c', 'a'])
    expect(move(['a', 'b', 'c'], 0, -1)).toEqual(['a', 'b', 'c'])
  })
})

describe('two devices saving at once', () => {
  const base: Workspace = {
    v: 1,
    layouts: [newLayout('A', SYMS, 'a'), newLayout('B', SYMS, 'b')],
  }
  const edit = (id: string, patch: object): Workspace => ({
    ...base,
    layouts: base.layouts.map((l) => (l.id === id ? { ...l, ...patch } : l)),
  })
  const names = (w: unknown) => (w as Workspace).layouts.map((l) => l.name)

  it('keeps both edits, also inside one layout', () => {
    expect(names(merge3(base, edit('a', { name: 'A1' }), edit('b', { name: 'B1' })))).toEqual(['A1', 'B1'])
    const m = merge3(base, edit('a', { name: 'A1' }), edit('a', { grid: '4' })) as Workspace
    expect(m.layouts[0]).toMatchObject({ name: 'A1', grid: '4' })
  })
  it('keeps layouts added on both sides', () => {
    const local = { ...base, layouts: [...base.layouts, newLayout('L', SYMS, 'l')] }
    const remote = { ...base, layouts: [...base.layouts, newLayout('R', SYMS, 'r')] }
    expect(names(merge3(base, local, remote)).sort()).toEqual(['A', 'B', 'L', 'R'])
  })
  it('honours a delete unless the other side changed that layout', () => {
    const without = { ...base, layouts: [base.layouts[1]!] }
    expect(names(merge3(base, without, edit('b', { name: 'B1' })))).toEqual(['B1'])
    expect(names(merge3(base, without, edit('a', { name: 'A1' }))).sort()).toEqual(['A1', 'B'])
  })
  it('keeps this device’s order and the other device’s new symbols', () => {
    expect(merge3(['a', 'b', 'c'], ['c', 'a', 'b'], ['a', 'b', 'c', 'd'])).toEqual(['c', 'd', 'a', 'b'])
    expect(merge3(['a', 'b', 'c'], ['a', 'c'], ['b', 'a', 'c'])).toEqual(['a', 'c'])
  })
  it('prefers the local value when both changed the same field', () => {
    expect(merge3({ x: 1, y: 1 }, { x: 2, y: 1 }, { x: 3, y: 4 })).toEqual({ x: 2, y: 4 })
  })
})
