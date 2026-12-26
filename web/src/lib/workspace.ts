import { migrateIndicators, type IndicatorConfig } from '../indicators/config'
import { MOST_RIVALS, RIVAL_COLORS, rivalColor, type Rival } from '../chart/rivals'
import { CHART_TYPES, type ChartType } from '../chart/types'
import { isTimeframe, type Timeframe } from './timeframe'

export const GRIDS = ['1', '2h', '2v', '3', '4', '6', '8', '9', '12', '16'] as const
export type GridId = (typeof GRIDS)[number]
export const MAX_CHARTS = 16

export const gridCount = (g: GridId): number => parseInt(g, 10)

const GRID_NAMES: Partial<Record<GridId, string>> = {
  '1': '1 chart',
  '2h': '2 charts, side by side',
  '2v': '2 charts, stacked',
}
export const gridName = (g: GridId): string => GRID_NAMES[g] ?? `${g} charts`

export interface ChartConfig {
  id: string
  symbol: string
  tf: Timeframe
  /** How the prices are drawn. */
  type: ChartType
  /** Symbols drawn as lines over this one, all as a change in percent. */
  compare: Rival[]
  log: boolean
  /** Upside down: low prices at the top, to look at a market without leaning one way. */
  flip: boolean
  indicators: IndicatorConfig[]
  /** Heights of the indicator panes as a share of the candle pane, by indicator id. */
  split: Record<string, number>
  /** Stocks only: with trading before and after regular hours. */
  ext: boolean
  /** Volume bars under the candles. */
  volume: boolean
  /** The names of the indicators over the candles are folded away. */
  folded: boolean
}

export interface Links {
  symbol: boolean
  tf: boolean
  crosshair: boolean
}

export interface Layout {
  id: string
  name: string
  grid: GridId
  /** May hold more charts than the grid shows, so shrinking a grid loses nothing. */
  charts: ChartConfig[]
  link: Links
}

export interface Workspace {
  v: number
  layouts: Layout[]
}

export interface WatchList {
  id: string
  name: string
  symbols: string[]
}

export interface Watchlists {
  v: number
  lists: WatchList[]
}

export const COLOR_SETS = ['garden', 'clear', 'east', 'mono'] as const
export type ColorSet = (typeof COLOR_SETS)[number]

export interface Prefs {
  v: number
  colors: ColorSet
  zone: 'local' | 'utc'
  /** Up and down change colours on a flipped chart, so that what looks like a rise has the colour of one. */
  flipColors: boolean
  /** Indicators kept at hand, by kind. */
  favourites?: string[]
}

export const WORKSPACE_VERSION = 1

let counter = 0
export function newId(): string {
  counter = (counter + 1) % 1296
  return (
    Date.now().toString(36) +
    counter.toString(36).padStart(2, '0') +
    Math.floor(Math.random() * 1679616)
      .toString(36)
      .padStart(4, '0')
  )
}

type Obj = Record<string, unknown>
const obj = (x: unknown): Obj => (typeof x === 'object' && x !== null && !Array.isArray(x) ? (x as Obj) : {})
const list = (x: unknown): unknown[] => (Array.isArray(x) ? x : [])
const text = (x: unknown, fallback: string): string =>
  typeof x === 'string' && x.trim() ? x.trim().slice(0, 60) : fallback
const isSymbol = (x: unknown): x is string => typeof x === 'string' && /^[^:\s]+:\S+$/.test(x)
const version = (x: unknown): number => (typeof x === 'number' && x > WORKSPACE_VERSION ? x : WORKSPACE_VERSION)

function uniqueId(x: unknown, seen: Set<string>): string {
  const id = typeof x === 'string' && x && !seen.has(x) ? x : newId()
  seen.add(id)
  return id
}

// Unknown fields are spread through on purpose: a cached older client must not erase what a newer one saved.
export function migrateWorkspace(raw: unknown, symbols: readonly string[]): Workspace {
  const src = obj(raw)
  const seen = new Set<string>()
  const layouts = list(src['layouts']).map((entry, i): Layout => {
    const l = obj(entry)
    const chartIds = new Set<string>()
    const charts = list(l['charts'])
      .map(obj)
      .filter((c) => isSymbol(c['symbol']))
      .slice(0, MAX_CHARTS)
      .map(
        (c): ChartConfig => ({
          ...c,
          id: uniqueId(c['id'], chartIds),
          symbol: c['symbol'] as string,
          tf: isTimeframe(c['tf']) ? c['tf'] : '1h',
          type: CHART_TYPES.includes(c['type'] as ChartType) ? (c['type'] as ChartType) : 'candles',
          compare: list(c['compare'])
            .map(obj)
            .filter((r) => isSymbol(r['symbol']))
            .slice(0, MOST_RIVALS)
            .map((r, k): Rival => ({ ...r, symbol: r['symbol'] as string, color: rivalColor(text(r['color'], RIVAL_COLORS[k]!)) })),
          log: c['log'] === true,
          flip: c['flip'] === true,
          indicators: migrateIndicators(c['indicators'], newId),
          split: Object.fromEntries(
            Object.entries(obj(c['split'])).filter((e): e is [string, number] => typeof e[1] === 'number' && e[1] > 0),
          ),
          ext: c['ext'] === true,
          volume: c['volume'] !== false,
          folded: c['folded'] === true,
        }),
      )
    const link = obj(l['link'])
    const layout: Layout = {
      ...l,
      id: uniqueId(l['id'], seen),
      name: text(l['name'], `Layout ${i + 1}`),
      grid: GRIDS.includes(l['grid'] as GridId) ? (l['grid'] as GridId) : '1',
      charts,
      link: {
        ...link,
        symbol: link['symbol'] === true,
        tf: link['tf'] === true,
        crosshair: link['crosshair'] !== false,
      },
    }
    return fillCharts(layout, symbols)
  })
  if (layouts.length === 0) layouts.push(newLayout('Main', symbols, 'main', '1'))
  return { ...src, v: version(src['v']), layouts }
}

export function newLayout(name: string, symbols: readonly string[], id = newId(), grid: GridId = '1'): Layout {
  return fillCharts({ id, name, grid, charts: [], link: { symbol: false, tf: false, crosshair: true } }, symbols)
}

/** Adds charts until the grid is full, taking symbols from the list that are not on screen yet. */
export function fillCharts(layout: Layout, symbols: readonly string[]): Layout {
  const need = gridCount(layout.grid)
  if (layout.charts.length >= need) return layout
  const charts = [...layout.charts]
  const pool = symbols.length ? symbols : charts.length ? charts.map((c) => c.symbol) : ['coinbase:BTC-USD']
  const tf = charts[0]?.tf ?? '1h'
  while (charts.length < need) {
    const used = new Set(charts.map((c) => c.symbol))
    const symbol = layout.link.symbol && charts[0] ? charts[0].symbol : pool.find((s) => !used.has(s))
    // Ids derive from the slot so that two devices seeding the same layout agree.
    let id = `${layout.id}-${charts.length}`
    if (charts.some((c) => c.id === id)) id = newId()
    const indicators = structuredClone(charts[0]?.indicators ?? [])
    charts.push({
      id,
      symbol: symbol ?? pool[charts.length % pool.length]!,
      tf,
      type: charts[0]?.type ?? 'candles',
      compare: [],
      log: false,
      flip: false,
      indicators,
      split: { ...charts[0]?.split },
      ext: charts[0]?.ext ?? false,
      volume: charts[0]?.volume ?? true,
      folded: charts[0]?.folded ?? false,
    })
  }
  return { ...layout, charts }
}

export function migrateWatchlists(raw: unknown, seed: readonly string[]): Watchlists {
  const src = obj(raw)
  const seen = new Set<string>()
  const lists = list(src['lists']).map((entry, i): WatchList => {
    const l = obj(entry)
    return {
      ...l,
      id: uniqueId(l['id'], seen),
      name: text(l['name'], `List ${i + 1}`),
      symbols: [...new Set(list(l['symbols']).filter(isSymbol))].slice(0, 200),
    }
  })
  if (lists.length === 0) lists.push({ id: 'main', name: 'Watchlist', symbols: [...seed] })
  return { ...src, v: version(src['v']), lists }
}

export function migratePrefs(raw: unknown): Prefs {
  const src = obj(raw)
  return {
    ...src,
    v: version(src['v']),
    colors: COLOR_SETS.includes(src['colors'] as ColorSet) ? (src['colors'] as ColorSet) : 'garden',
    zone: src['zone'] === 'utc' ? 'utc' : 'local',
    flipColors: src['flipColors'] !== false,
    ...(Array.isArray(src['favourites']) && { favourites: src['favourites'].filter((x): x is string => typeof x === 'string') }),
  }
}

export function patchChart(layout: Layout, chartId: string, patch: Partial<Omit<ChartConfig, 'id'>>): Layout {
  const shown = gridCount(layout.grid)
  const { symbol, tf, ...own } = patch
  return {
    ...layout,
    charts: layout.charts.map((c, i) => {
      const self = c.id === chartId
      const next = { ...c }
      if (self) Object.assign(next, own)
      if (symbol !== undefined && (self || (layout.link.symbol && i < shown))) next.symbol = symbol
      if (tf !== undefined && (self || (layout.link.tf && i < shown))) next.tf = tf
      return next
    }),
  }
}

export function copyName(name: string, taken: readonly string[]): string {
  const stem = name.replace(/ copy( \d+)?$/, '')
  let candidate = `${stem} copy`
  for (let n = 2; taken.includes(candidate); n++) candidate = `${stem} copy ${n}`
  return candidate
}

export function move<T>(items: readonly T[], from: number, to: number): T[] {
  const out = [...items]
  const target = Math.max(0, Math.min(items.length - 1, to))
  const [item] = out.splice(from, 1)
  if (item === undefined) return [...items]
  out.splice(target, 0, item)
  return out
}
