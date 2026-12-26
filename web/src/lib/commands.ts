const wordsOf = (text: string): string[] => text.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean)

/** Whether every word typed starts some word of the text. */
export function matches(text: string, query: string): boolean {
  const words = wordsOf(text)
  return wordsOf(query).every((typed) => words.some((w) => w.startsWith(typed)))
}

/** Whether the words typed start words that follow one another, which says more than the same words apart. */
export function together(text: string, query: string): boolean {
  const words = wordsOf(text)
  const typed = wordsOf(query)
  return typed.length > 0 && words.some((_, i) => typed.every((t, j) => words[i + j]?.startsWith(t)))
}

/** Words that say what to do with a market, not which one. */
const VERBS = new Set(['open', 'new', 'alert', 'on', 'compare', 'with', 'add', 'to', 'watch', 'watchlist', 'remove', 'from'])

/** The part of what is typed that names a market: in "alert on eth" it is "eth". */
export function marketIn(query: string): string {
  const words = wordsOf(query)
  const rest = words.filter((w) => !VERBS.has(w))
  // Only verbs, such as the ticker ON by itself, is taken as written.
  return rest.length && rest.length < words.length ? rest.join(' ') : query.trim()
}

/**
 * Whether something that answers to these verbs is what was asked for: "alert on bitcoin" asks
 * for the alert, whatever the market is called. With no market named apart, everything is.
 */
export function asked(verbs: string, query: string): boolean {
  if (marketIn(query) === query.trim()) return true
  // "watchlist" says where, not what to do: it must not turn "watch btc" into taking btc off.
  const said = wordsOf(query).filter((w) => VERBS.has(w) && w !== 'watchlist')
  return matches(verbs, said.join(' '))
}

/** Whether a market is one the typed text is after: by its ticker, with or without the stroke, or by its name. */
export function sought(market: { base: string; quote: string; name: string }, query: string): boolean {
  const typed = query.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '')
  if (!typed) return false
  return `${market.base}${market.quote}`.toLowerCase().startsWith(typed) || matches(market.name, query)
}
