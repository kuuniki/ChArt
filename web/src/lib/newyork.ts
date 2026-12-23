const DAY = 86400
const years = new Map<number, [from: number, to: number]>()

/** Unix seconds of 00:00 UTC on the nth Sunday of a month (0 = January). */
function sunday(year: number, month: number, n: number): number {
  const first = Date.UTC(year, month, 1) / 1000
  const weekday = new Date(first * 1000).getUTCDay()
  return first + ((7 - weekday) % 7) * DAY + (n - 1) * 7 * DAY
}

/** Seconds to add to UTC for New York time: clocks change on the second Sunday of March and the first of November. */
export function nyOffset(t: number): number {
  const year = new Date(t * 1000).getUTCFullYear()
  let summer = years.get(year)
  if (!summer) years.set(year, (summer = [sunday(year, 2, 2) + 7 * 3600, sunday(year, 10, 1) + 6 * 3600]))
  return t >= summer[0] && t < summer[1] ? -4 * 3600 : -5 * 3600
}

/** Forex days run from 17:00 to 17:00 New York time. This moves a time so that its UTC date is the trading date. */
export const forexDay = (t: number): number => t + nyOffset(t) + 7 * 3600
