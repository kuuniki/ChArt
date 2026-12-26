// The order of a watchlist, and the shapes drawn in its rows.

export type SortBy = 'own' | 'name' | 'change'
export interface Sort {
  by: SortBy
  /** The other way round: Z to A, or the biggest fall first. */
  back: boolean
}

/** A new key starts its natural way; the key already in use turns round. */
export function pickSort(sort: Sort, by: SortBy): Sort {
  return { by, back: by !== 'own' && sort.by === by && !sort.back }
}

export function sorted(symbols: readonly string[], sort: Sort, name: (s: string) => string, change: (s: string) => number): string[] {
  if (sort.by === 'own') return [...symbols]
  const way = sort.back ? -1 : 1
  return [...symbols].sort((a, b) => {
    if (sort.by === 'name') return way * name(a).localeCompare(name(b))
    const x = change(a)
    const y = change(b)
    // Without a price a symbol goes last, whichever way round.
    if (Number.isNaN(x) || Number.isNaN(y)) return Number(Number.isNaN(x)) - Number(Number.isNaN(y))
    return way * (y - x)
  })
}

/** Where a price stands between a low and a high, from 0 to 1. */
export function rangeAt(price: number, low: number, high: number): number {
  if (!(high > low)) return 0.5
  return Math.min(1, Math.max(0, (price - low) / (high - low)))
}

/** An SVG path through the values, filling a box of this size. */
export function sparkPath(values: readonly number[], width: number, height: number): string {
  if (values.length < 2) return ''
  const low = Math.min(...values)
  const high = Math.max(...values)
  const step = width / (values.length - 1)
  // One unit in from the top and bottom, so that the line is not cut.
  const y = (v: number) => (1 + (1 - rangeAt(v, low, high)) * (height - 2)).toFixed(1)
  return values.map((v, i) => `${i ? 'L' : 'M'}${(i * step).toFixed(1)} ${y(v)}`).join('')
}
