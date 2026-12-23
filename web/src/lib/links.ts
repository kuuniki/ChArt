/**
 * The addresses of TradingView scripts in a text. A field of one line drops the line breaks of
 * what is pasted into it, so links may stand directly behind each other.
 */
export function linksIn(text: string): string[] {
  const parts = text.split(/(?=https?:\/\/)|[\s,;<>"']+/i)
  return [...new Set(parts.filter((p) => /(^|[/.])tradingview\.com\/.*\bscript\/\w/i.test(p)))]
}

/** Whether this is code and not a name or a link. */
export const isCode = (text: string): boolean => /^\s*\/\/\s*@version\s*=/m.test(text) || /^\s*(indicator|study|strategy)\s*\(/m.test(text)
