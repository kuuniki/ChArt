/** What the Rust library says about its indicators. Mirrors `crates/indicators/src/meta.rs`. */
export type Plot =
  | 'line'
  | 'step'
  | 'dots'
  | 'histogram'
  | 'segment'
  | 'mark'
  | 'candles'
  | 'background'
  | 'shape'
  | 'hidden'
  | 'breaks'
  | 'area'
  | 'crosses'
  | 'columns'
  | 'level'
  | 'ohlc'
  | 'alert'
  | 'tint'
/** Outputs whose numbers are prices or amounts, for the names above the chart, the axis and alerts. */
export const NUMBERS: ReadonlySet<Plot> = new Set(['line', 'breaks', 'step', 'dots', 'crosses', 'histogram', 'columns', 'area', 'segment'])
export type Coloring = 'solid' | 'change' | 'sign' | 'candle' | 'packed'
export type Group = 'script' | 'averages' | 'bands' | 'trend' | 'structure' | 'momentum' | 'volume' | 'volatility'
export type Format = 'price' | 'volume' | 'number'
export type Dash = 'solid' | 'dashed' | 'dotted'
export type Sign =
  | 'up'
  | 'down'
  | 'dot'
  | 'cross'
  | 'diamond'
  | 'label'
  | 'arrowup'
  | 'arrowdown'
  | 'square'
  | 'flag'
  | 'x'
  | 'char'
export type Place = 'above' | 'below' | 'value' | 'top' | 'bottom'

export interface Mark {
  sign: Sign
  place: Place
  text: string
  /** 1 to 5; 0 follows the space between the bars. */
  size: number
  ink: string | null
}

export interface Output {
  id: string
  name: string
  plot: Plot
  color: string
  color_down: string
  coloring: Coloring
  mark: Mark | null
  by: string | null
  tint: string | null
  off: boolean
  width: number
  dash: Dash
  base: number
  main: boolean
  candle: [string, string, string] | null
  message: string
}

export type Param = { id: string; name: string; group?: string; tip?: string } & (
  | { type: 'int'; default: number; min: number; max: number }
  | { type: 'float'; default: number; min: number; max: number; step: number }
  | { type: 'bool'; default: boolean }
  | { type: 'source'; default: string }
  | { type: 'choice'; default: string; options: string[] }
  | { type: 'color'; default: string }
  | { type: 'text'; default: string; long: boolean }
  | { type: 'span'; default: string }
  | { type: 'time'; default: number }
)

export interface Fill {
  a: string
  b: string
  color: string
  color_down: string
  tint: string | null
  /** Upper price, lower price, and the color of each. */
  gradient: [string, string, string, string] | null
}

export interface Meta {
  id: string
  name: string
  short: string
  group: Group
  pane: 'overlay' | 'separate'
  format: Format
  uses_volume: boolean
  cumulative: boolean
  /** Its pane stays the right way up on a flipped chart. */
  upright: boolean
  params: Param[]
  outputs: Output[]
  levels: { value: number; name: string }[]
  fills: Fill[]
  credit: { author: string; link: string; licence: string } | null
}

export interface Registry {
  sources: string[]
  indicators: Meta[]
}

/** 0xRRGGBBAA, or `true` for the color of the output. */
export type Ink = number | true

export interface Stroke {
  ink: Ink
  width: number
  dash: Dash
}

export type Extend = 'none' | 'left' | 'right' | 'both'

export interface Words {
  text: string
  ink: Ink
  /** In pixels; 0 finds one that fits. */
  size: number
  /** -1 left or top, 0 middle, 1 right or bottom. */
  across: number
  down: number
  /** New lines wherever the box ends. */
  wrap: boolean
}

export interface Cell {
  words: Words
  fill: Ink | null
  /** Columns and rows it takes; 0 when another cell lies over it. */
  span: [number, number]
  /** Least size, in percent of the pane. */
  width: number
  height: number
  tip: string
}

type Four = [number, number, number, number]

/** `x` counts bars from the first one. `main` ones belong over the candles whatever pane the rest is in. */
export type Shape = { output: string; main: boolean } & (
  | { form: 'line'; at: Four; stroke: Stroke; extend: Extend; heads: [boolean, boolean]; words: Words | null }
  | { form: 'box'; at: Four; stroke: Stroke | null; fill: Ink | null; extend: Extend; words: Words | null }
  | { form: 'label'; x: number; y: number; place: Place; style: string; ink: Ink | null; words: Words; tip: string }
  | { form: 'between'; a: Four; b: Four; extend: Extend; ink: Ink }
  | { form: 'path'; points: [number, number][]; stroke: Stroke | null; fill: Ink | null; curved: boolean; closed: boolean }
  | { form: 'table'; place: string; fill: Ink | null; frame: Stroke | null; lines: Stroke | null; rows: Cell[][] }
)

export interface Extras {
  offsets: number[]
  segments: { output: string; bars_back: number; from: number; to: number }[]
  shapes: Shape[]
  /** What is only known about an output after a run: its color, width, words. */
  looks: { output: string; what: string; value: unknown }[]
  /** Why it stopped. */
  error: string | null
  notes: string[]
  /** Only for strategies: profit as a part of the money at the start, and how many trades that took. */
  score: [number, number] | null
}

export const NO_EXTRAS: Extras = { offsets: [], segments: [], shapes: [], looks: [], error: null, notes: [], score: null }

/** One deal of a strategy. While it is open, `exit` and `end` are the newest price and bar. */
export interface Trade {
  long: boolean
  qty: number
  entry: number
  start: number
  exit: number
  end: number
  profit: number
  /** Profit as a part of what was paid. */
  part: number
  name: string
  exit_name: string
}

/** What came of the orders of a strategy. */
export interface Results {
  capital: number
  net: number
  gains: number
  losses: number
  won: number
  lost: number
  fees: number
  drawdown: number
  drawdown_part: number
  /** What buying on the first bar and holding would have made, as a part. */
  hold: number
  bars: number
  from: number
  /** Closed, oldest first. */
  trades: Trade[]
  open: Trade[]
}

/** Only scripts ask about it. */
export interface About {
  ticker: string
  exchange: string
  kind: string
  name: string
  currency: string
  base: string
  tick: number
}

/** A script with all that it needs, as the server keeps it. */
export interface Code {
  id: string
  name: string
  author: string
  link: string
  source: string
  libraries: Record<string, string>
}

/** A script that is kept on the server, without its code. */
export interface ScriptInfo {
  id: string
  name: string
  short: string
  author: string
  link: string
  licence: string
  version: string
  /** When its code was saved, in seconds. */
  made: number
}

/** A script on TradingView. */
export interface FoundScript {
  part: string
  name: string
  author: string
  link: string
  likes: number
  /** Its code can be read. */
  open: boolean
}

/** What to bring in: from an address, from a list of results, or as pasted code. */
export type Wanted = { link: string } | { name: string } | { part: string; author: string; link: string } | { source: string; id?: string }

export type Learned = { meta: Meta; notes: string[] } | { line: number; problem: string }
