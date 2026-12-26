// Search results as pairs, and the short memory of what was chosen before.
import { symbolParts } from './format'
import type { SymbolInfo } from './types'

export interface Pair {
  key: string
  base: string
  quote: string
  name: string
  /** Where it trades, best first: the order the search gave. */
  markets: SymbolInfo[]
}

/** One entry for each pair, in the order each was first found. */
export function pairsOf(found: readonly SymbolInfo[]): Pair[] {
  const pairs = new Map<string, Pair>()
  for (const s of found) {
    const { base, quote } = symbolParts(s.id, s)
    const key = `${base}/${quote}/${s.kind}`
    const pair = pairs.get(key)
    if (pair) pair.markets.push(s)
    else pairs.set(key, { key, base, quote, name: s.name, markets: [s] })
  }
  return [...pairs.values()]
}

export const MOST_RECENT = 8

/** The list with this one in front, and no more than a few. */
export function bumped(list: readonly string[], id: string): string[] {
  return [id, ...list.filter((x) => x !== id)].slice(0, MOST_RECENT)
}

/** What was chosen since the list was cleared stays in front of what comes back. */
export function merged(now: readonly string[], before: readonly string[]): string[] {
  return [...now, ...before.filter((x) => !now.includes(x))].slice(0, MOST_RECENT)
}
