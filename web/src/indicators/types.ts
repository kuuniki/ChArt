/** What the Rust library says about its indicators. Mirrors `crates/indicators/src/meta.rs`. */
export type Plot = 'line' | 'step' | 'dots' | 'histogram' | 'segment' | 'hidden'
export type Coloring = 'solid' | 'change' | 'sign' | 'candle'
export type Group = 'averages' | 'bands' | 'trend' | 'momentum' | 'volume' | 'volatility'
export type Format = 'price' | 'volume' | 'number'

export interface Output {
  id: string
  name: string
  plot: Plot
  color: string
  color_down: string
  coloring: Coloring
}

export type Param = { id: string; name: string } & (
  | { type: 'int'; default: number; min: number; max: number }
  | { type: 'float'; default: number; min: number; max: number; step: number }
  | { type: 'bool'; default: boolean }
  | { type: 'source'; default: string }
  | { type: 'choice'; default: string; options: string[] }
)

export interface Fill {
  a: string
  b: string
  color: string
  color_down: string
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
  params: Param[]
  outputs: Output[]
  levels: { value: number; name: string }[]
  fills: Fill[]
}

export interface Registry {
  sources: string[]
  indicators: Meta[]
}

export interface Extras {
  offsets: number[]
  segments: { output: string; bars_back: number; from: number; to: number }[]
}
