const MINUS = '\u2212'
const cache = new Map<number, Intl.NumberFormat>()

function fixed(digits: number): Intl.NumberFormat {
  let f = cache.get(digits)
  if (!f) {
    f = new Intl.NumberFormat('en-US', { minimumFractionDigits: digits, maximumFractionDigits: digits })
    cache.set(digits, f)
  }
  return f
}

/** Decimal places needed to write a tick exactly: 0.01 → 2, 0.25 → 2, 1e-8 → 8, 5 → 0. */
export function tickDigits(tick: number): number {
  if (!Number.isFinite(tick) || tick <= 0) return 2
  for (let d = 0; d <= 12; d++) {
    const scaled = tick * 10 ** d
    if (Math.round(scaled) >= 1 && Math.abs(scaled - Math.round(scaled)) < 1e-6 * scaled) return d
  }
  return 12
}

/** Used only until the real tick is known. */
export function guessTick(price: number): number {
  const p = Math.abs(price)
  if (!Number.isFinite(p) || p === 0 || p >= 1) return 0.01
  return 10 ** -Math.min(10, Math.ceil(-Math.log10(p)) + 4)
}

export function formatPrice(value: number, tick: number): string {
  if (!Number.isFinite(value)) return '–'
  const text = fixed(tickDigits(tick)).format(Math.abs(value))
  return value < 0 ? MINUS + text : text
}

export function formatPercent(ratio: number): string {
  if (!Number.isFinite(ratio)) return '–'
  const text = fixed(2).format(Math.abs(ratio * 100))
  if (text === '0.00') return '0.00%'
  return `${ratio < 0 ? MINUS : '+'}${text}%`
}

/** An amount with its sign, in whole units once those say enough. */
export function formatMoney(v: number, signed = true): string {
  if (!Number.isFinite(v)) return '–'
  const text = fixed(Math.abs(v) >= 1e5 ? 0 : 2).format(Math.abs(v))
  if (!/[1-9]/.test(text)) return text
  return (v < 0 ? MINUS : signed ? '+' : '') + text
}

export function formatVolume(v: number): string {
  if (!Number.isFinite(v)) return '–'
  const units: [number, string][] = [
    [1e12, 'T'],
    [1e9, 'B'],
    [1e6, 'M'],
    [1e3, 'K'],
  ]
  for (const [size, unit] of units) if (v >= size * 0.99995) return fixed(2).format(v / size) + unit
  if (v === 0) return '0'
  return fixed(v >= 100 ? 1 : v >= 1 ? 2 : 4).format(v)
}

export function formatCountdown(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds))
  const d = Math.floor(s / 86400)
  const h = Math.floor((s % 86400) / 3600)
  const m = Math.floor((s % 3600) / 60)
  const pad = (n: number) => String(n).padStart(2, '0')
  if (d > 0) return `${d}d ${pad(h)}h`
  if (h > 0) return `${h}:${pad(m)}:${pad(s % 60)}`
  return `${pad(m)}:${pad(s % 60)}`
}

export type Zone = 'local' | 'utc'
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']
const DAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']

/** A Date whose UTC getters read as wall-clock time in the zone. */
export function wallClock(t: number, zone: Zone): Date {
  const ms = t * 1000
  return zone === 'utc' ? new Date(ms) : new Date(ms - new Date(ms).getTimezoneOffset() * 60000)
}

const hm = (d: Date) => `${String(d.getUTCHours()).padStart(2, '0')}:${String(d.getUTCMinutes()).padStart(2, '0')}`

export function formatStamp(t: number, zone: Zone, daily: boolean): string {
  const d = wallClock(t, daily ? 'utc' : zone)
  const day = `${DAYS[d.getUTCDay()]} ${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}`
  return daily ? day : `${day}  ${hm(d)}`
}

/** As short as it can be: the time today, the date without the year this year. */
export function formatWhen(t: number, zone: Zone, now = Date.now() / 1000): string {
  const [d, today] = [wallClock(t, zone), wallClock(now, zone)]
  const year = d.getUTCFullYear() === today.getUTCFullYear()
  const date = `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]}`
  if (year && date === `${today.getUTCDate()} ${MONTHS[today.getUTCMonth()]}`) return hm(d)
  return year ? `${date} ${hm(d)}` : `${date} ${d.getUTCFullYear()}`
}

export function formatDay(t: number, zone: Zone): string {
  const d = wallClock(t, zone)
  return `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}`
}

/** The two largest units: 3d 4h, 5h 30m. */
export function formatSpan(seconds: number): string {
  const m = Math.max(0, Math.round(seconds / 60))
  const parts: [number, string][] = [
    [Math.floor(m / 1440), 'd'],
    [Math.floor(m / 60) % 24, 'h'],
    [m % 60, 'm'],
  ]
  const from = parts.findIndex(([n]) => n > 0)
  if (from < 0) return '0m'
  return parts
    .slice(from, from + 2)
    .filter(([n]) => n > 0)
    .map(([n, unit]) => n + unit)
    .join(' ')
}

/** `kind` follows Lightweight Charts' TickMarkType: 0 year, 1 month, 2 day, 3 and 4 time. */
export function formatAxisMark(t: number, kind: number, zone: Zone, daily: boolean): string {
  const d = wallClock(t, daily ? 'utc' : zone)
  if (kind === 0) return String(d.getUTCFullYear())
  if (kind === 1) return MONTHS[d.getUTCMonth()] ?? ''
  if (kind === 2) return String(d.getUTCDate())
  return hm(d)
}

const ALONE = ['stock', 'etf', 'index']

/** Stocks and indices go by their ticker alone, everything else is a pair. */
export function symbolParts(
  id: string,
  info?: { base: string; quote: string; kind?: string },
): { base: string; quote: string } {
  if (info) return { base: info.base, quote: ALONE.includes(info.kind ?? '') ? '' : info.quote }
  const native = id.slice(id.indexOf(':') + 1)
  const [base, quote] = native.split(/[-/_]/)
  return { base: base || native, quote: quote ?? '' }
}
