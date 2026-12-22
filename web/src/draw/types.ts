export const KINDS = [
  'trend',
  'ray',
  'extended',
  'hline',
  'hray',
  'vline',
  'channel',
  'rect',
  'fib',
  'fibext',
  'long',
  'short',
  'measure',
  'text',
  'arrow',
  'brush',
] as const
export type Kind = (typeof KINDS)[number]

/** Unix seconds and a price. Never a bar index, so a drawing means the same on every timeframe. */
export interface Point {
  readonly time: number
  readonly price: number
}

export type LineLook = 'solid' | 'dashed' | 'dotted'
export type Weight = 1 | 2 | 3 | 4

export interface Style {
  /** `#rrggbb` */
  readonly color: string
  /** Line width in px. For text it picks one of four sizes. */
  readonly width: Weight
  readonly line: LineLook
}

export interface Drawing {
  readonly id: string
  readonly kind: Kind
  readonly points: readonly Point[]
  readonly style: Style
  readonly text: string
  readonly locked: boolean
  readonly hidden: boolean
}

export const DOC_VERSION = 1

export interface DrawingDoc {
  readonly version: typeof DOC_VERSION
  readonly symbol: string
  /** Bottom to top. */
  readonly drawings: readonly Drawing[]
}

export interface Px {
  readonly x: number
  readonly y: number
}

/** `[time, open, high, low, close, ...]`, the same tuple the rest of the app uses. */
export type BarLike = readonly [t: number, o: number, h: number, l: number, c: number, ...rest: number[]]
