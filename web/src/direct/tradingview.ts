import type { FoundScript } from '../indicators/types'
import { DirectError } from './errors'

/*
 * Finds open scripts on TradingView and reads their code, as `crates/server/src/scripts/tradingview.rs`
 * does. A browser may not ask that site itself, so `cloudflare/worker.ts` passes these few questions on.
 */

const WWW = 'https://www.tradingview.com'
const OWN_SHOWN = 6
const DAY_MS = 86_400_000
const PATIENCE_MS = 25_000
const CLOSED = 'The author keeps the code of this script closed, so it cannot be brought over.'
const CHANGED = 'TradingView answered in a way that Wickit does not know. Paste the code of the script instead.'

export interface Fetched {
  part: string
  name: string
  author: string
  link: string
  version: string
  source: string
}

const missing = (why: string) => new DirectError(404, why)
const useless = (why: string) => new DirectError(422, why)
const changed = () => new DirectError(502, CHANGED)

/** The short code of a script in its address, wherever it stands in the text: `…/script/AbC123xy-Name/`. */
export function codeIn(link: string): string | null {
  const at = link.indexOf('tradingview.com/')
  // Not `nottradingview.com`.
  if (at < 0 || (at > 0 && !'./'.includes(link[at - 1]!))) return null
  const parts = link.slice(at + 'tradingview.com/'.length).split(/[/?#]/)
  // Some addresses begin with a language.
  const script = parts.slice(0, 3).indexOf('script')
  const code = script < 0 ? undefined : parts[script + 1]?.split('-')[0]
  return code && /^[A-Za-z0-9]{4,16}$/.test(code) ? code : null
}

/** Whether this can be one of TradingView's names for scripts, such as `PUB;0a1b2c` or `STD;MACD`. */
export const plausible = (part: string): boolean => part.length <= 200 && /^(PUB|STD);[!-~]+$/.test(part)

type Json = Record<string, unknown>
const text = (value: unknown): string => (typeof value === 'string' ? value : '')
const object = (value: unknown): Json => (typeof value === 'object' && value !== null ? (value as Json) : {})

/** What the page says about the script it is for. Others, such as related ones, are on it too. */
export function ideaIn(page: string, code: string): Json | null {
  for (const block of page.split('<script type="application/prs.init-data+json"').slice(1)) {
    const json = block.slice(block.indexOf('>') + 1, block.indexOf('</script>'))
    if (!json.includes('ssrIdeaData')) continue
    let all: unknown
    try {
      all = JSON.parse(json)
    } catch {
      continue
    }
    for (const part of Object.values(object(all))) {
      const idea = object(object(part)['ssrIdeaData'])
      if (idea['uuid'] === code) return idea
    }
  }
  return null
}

const isLibrary = (listed: Json): boolean => object(listed['extra'])['kind'] === 'library'

/** One question through the Worker. */
async function ask(path: string, words: Record<string, string> = {}): Promise<Response> {
  let answer: Response
  try {
    answer = await fetch(`/tradingview/${path}?${new URLSearchParams(words)}`, { signal: AbortSignal.timeout(PATIENCE_MS) })
  } catch {
    throw new DirectError(502, 'TradingView could not be reached. Try again in a moment.')
  }
  if (answer.status === 401) throw new DirectError(401, 'Open your private link again, then try once more.')
  if (answer.status === 429) throw new DirectError(502, 'TradingView is asking us to slow down. Try again in a minute.')
  if (answer.status >= 500) throw new DirectError(502, 'TradingView could not be reached. Try again in a moment.')
  return answer
}

async function list(answer: Response): Promise<Json[]> {
  const all: unknown = answer.ok ? await answer.json().catch(() => null) : null
  if (!Array.isArray(all)) throw changed()
  return all.map(object)
}

export class TradingView {
  private own: { at: number; list: FoundScript[] } | null = null

  /** Follows a link to the page of a script and reads its code. */
  async byLink(link: string): Promise<Fetched> {
    const code = codeIn(link)
    if (!code) throw missing('This is not the address of a script. It looks like tradingview.com/script/… with a code behind it.')
    const answer = await ask(`page/${code}`)
    if (answer.status === 404 || answer.status === 410) throw missing('There is no script at this address.')
    if (!answer.ok) throw changed()
    const idea = ideaIn(await answer.text(), code)
    const script = object(idea?.['script'])
    const part = text(script['script_id_part'])
    if (!plausible(part)) throw changed()
    if (Number(script['access']) > 1) throw useless(CLOSED)
    return this.byPart(part, text(object(idea?.['user'])['username']), `${WWW}/script/${code}/`)
  }

  async byPart(part: string, author: string, link: string): Promise<Fetched> {
    const code = await this.code(part, 'last')
    if (isLibrary(code)) throw useless('This is a library for other scripts. It draws nothing itself.')
    return { part, author, link, name: text(code['scriptName']), version: text(code['version']), source: text(code['source']) }
  }

  /** Exactly this name. */
  async byName(name: string): Promise<Fetched> {
    const hit = (await this.find(name)).find((f) => f.open && f.name.toLowerCase() === name.toLowerCase())
    if (!hit) throw missing(`TradingView has no open indicator with exactly this name: ${name}.`)
    return this.byPart(hit.part, hit.author, hit.link)
  }

  /** The code of a library such as `TradingView/ta/9`. */
  async library(path: string): Promise<string> {
    const answer = await ask('libraries', { path })
    const found = answer.ok ? (await list(answer)).find((l) => l['libId'] === path) : undefined
    if (!found) throw useless(`The library ${path} is not on TradingView, or it is private.`)
    return text((await this.code(text(found['scriptIdPart']), text(found['version'])))['source'])
  }

  /** TradingView's own scripts with these words in their name, then the ones that people published. */
  async find(words: string): Promise<FoundScript[]> {
    const [own, published] = await Promise.allSettled([this.standard(), this.published(words)])
    const wanted = words.toLowerCase().split(/\s+/).filter(Boolean)
    const found = (own.status === 'fulfilled' ? own.value : [])
      .filter((f) => wanted.every((w) => f.name.toLowerCase().includes(w)))
      // The closest name first.
      .sort((a, b) => a.name.length - b.name.length)
      .slice(0, OWN_SHOWN)
    if (published.status === 'fulfilled') return [...found, ...published.value]
    if (found.length === 0) throw published.reason
    return found
  }

  private async published(search: string): Promise<FoundScript[]> {
    const answer = await ask('search', { search })
    const all: unknown = answer.ok ? object(await answer.json().catch(() => null))['results'] : null
    if (!Array.isArray(all)) throw changed()
    return all
      .map(object)
      .filter((h) => !isLibrary(h) && plausible(text(h['scriptIdPart'])))
      .map((h) => ({
        part: text(h['scriptIdPart']),
        name: text(h['scriptName']),
        author: text(object(h['author'])['username']),
        link: `${WWW}/script/${encodeURIComponent(text(h['imageUrl']))}/`,
        likes: Number(h['agreeCount']) || 0,
        open: h['access'] === 1,
      }))
  }

  /** TradingView's own. The list hardly ever changes. */
  private async standard(): Promise<FoundScript[]> {
    if (this.own && Date.now() - this.own.at < DAY_MS) return this.own.list
    const all = (await list(await ask('standard')))
      .filter((l) => l['scriptAccess'] === 'open_no_auth' && !isLibrary(l) && plausible(text(l['scriptIdPart'])))
      .map((l) => ({ part: text(l['scriptIdPart']), name: text(l['scriptName']), author: 'TradingView', link: '', likes: 0, open: true }))
    this.own = { at: Date.now(), list: all }
    return all
  }

  private async code(part: string, version: string): Promise<Json> {
    const answer = await ask('code', { part, version })
    if (answer.status === 403) throw useless(CLOSED)
    if (answer.status === 404) throw missing('TradingView does not have this script any more.')
    if (!answer.ok) throw changed()
    const code = object(await answer.json().catch(() => null))
    if (typeof code['source'] !== 'string') throw changed()
    if (!code['source'] || !text(code['scriptAccess']).startsWith('open')) throw useless(CLOSED)
    return code
  }
}
