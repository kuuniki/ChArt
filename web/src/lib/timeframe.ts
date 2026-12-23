export const TIMEFRAMES = ['1m', '5m', '15m', '30m', '1h', '2h', '4h', '1D', '1W'] as const
export type Timeframe = (typeof TIMEFRAMES)[number]

const SECONDS: Record<Timeframe, number> = {
  '1m': 60,
  '5m': 300,
  '15m': 900,
  '30m': 1800,
  '1h': 3600,
  '2h': 7200,
  '4h': 14400,
  '1D': 86400,
  '1W': 604800,
}

// 1970-01-01 was a Thursday, so the first Monday is four days in.
const FIRST_MONDAY = 4 * 86400

export const isTimeframe = (x: unknown): x is Timeframe => TIMEFRAMES.includes(x as Timeframe)
export const tfSeconds = (tf: Timeframe): number => SECONDS[tf]
export const isDaily = (tf: Timeframe): boolean => tf === '1D' || tf === '1W'

export function bucketStart(t: number, tf: Timeframe): number {
  const size = SECONDS[tf]
  const origin = tf === '1W' ? FIRST_MONDAY : 0
  return Math.floor((t - origin) / size) * size + origin
}

const NAMES: Record<Timeframe, string> = {
  '1m': '1 minute',
  '5m': '5 minutes',
  '15m': '15 minutes',
  '30m': '30 minutes',
  '1h': '1 hour',
  '2h': '2 hours',
  '4h': '4 hours',
  '1D': '1 day',
  '1W': '1 week',
}
export const tfName = (tf: Timeframe): string => NAMES[tf]

/** What was typed as a timeframe: 15, 60 and 240 are minutes; 4h, 1d and 1w say so themselves. Null when Wickit has no such bars. */
export function typedTimeframe(text: string): Timeframe | null {
  const m = /^(\d{1,4})([mhdw]?)$/i.exec(text)
  if (!m) return null
  const n = Number(m[1])
  const units = { m: 60, h: 3600, d: 86400, w: 604800 }
  const find = (seconds: number) => TIMEFRAMES.find((tf) => SECONDS[tf] === seconds) ?? null
  const unit = m[2]!.toLowerCase() as keyof typeof units | ''
  // Nobody means two or four minutes here.
  return unit ? find(n * units[unit]) : find(n === 2 || n === 4 ? n * 3600 : n * 60)
}
