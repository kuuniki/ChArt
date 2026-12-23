/**
 * The addresses of TradingView scripts in a text. A field of one line drops the line breaks of
 * what is pasted into it, so links may stand directly behind each other.
 */
export function linksIn(text: string): string[] {
  const parts = text.split(/(?=https?:\/\/)|[\s,;<>"']+/i)
  return [...new Set(parts.filter((p) => /(^|[/.])tradingview\.com\/.*\bscript\/\w/i.test(p)))]
}

/**
 * What a pasted text asks for. In a list, a line without a link is the name of an indicator:
 * TradingView's own have no address.
 */
export function wantedIn(text: string): ({ link: string } | { name: string })[] {
  const links = linksIn(text)
  const lines = text.split(/\r?\n/).map((l) => l.trim())
  const names = lines.filter((l) => l.length > 1 && linksIn(l).length === 0)
  const listed = names.length + links.length > 1 && links.length !== 1 && names.length <= 50 && names.every((n) => n.length <= 80)
  return [...links.map((link) => ({ link })), ...(listed ? [...new Set(names)].map((name) => ({ name })) : [])]
}

/** Whether this is code and not a name or a link. */
export const isCode = (text: string): boolean => /^\s*\/\/\s*@version\s*=/m.test(text) || /^\s*(indicator|study|strategy)\s*\(/m.test(text)
