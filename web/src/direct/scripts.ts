import type { Code, Learned, ScriptInfo, Wanted } from '../indicators/types'
import { DirectError } from './errors'
import type { Fetched, TradingView } from './tradingview'

const MOST = 600
const MAX_SOURCE = 1024 * 1024
const MAX_LIBRARIES = 40
/** How long a removed script can be put back, in seconds. */
const KEPT = 30 * 86_400
const FETCHING = 'wickit-direct.fetching'
const OFF = 'Fetching from TradingView is switched off in Settings. You can still paste the code of a script.'

/** A script as the server's backups have it. */
export interface Kept extends ScriptInfo {
  /** What TradingView calls it. Empty for pasted code. */
  origin: string
  source: string
  libraries: Record<string, string>
  /** When it was removed. */
  gone?: number
}

/** Reads code in the script engine. */
export interface Reader {
  read(code: Code): Promise<Learned>
  needs(source: string): Promise<{ libraries: string[] } | { line: number; problem: string }>
}

const now = (): number => Math.floor(Date.now() / 1000)
const problem = (p: { line: number; problem: string }): string => (p.line ? `Line ${p.line}: ${p.problem}` : p.problem)

const done = <T>(req: IDBRequest<T>): Promise<T> =>
  new Promise((ok, fail) => {
    req.onsuccess = () => ok(req.result)
    req.onerror = () => fail(req.error)
  })

/** Where the scripts of this browser are. Without IndexedDB they last as long as the page. */
class Drawer {
  private readonly memory = new Map<string, Kept>()
  private db: Promise<IDBDatabase> | undefined

  private open(): Promise<IDBDatabase> {
    this.db ??= new Promise<IDBDatabase>((ok, fail) => {
      const req = indexedDB.open('wickit-direct-scripts', 1)
      req.onupgradeneeded = () => req.result.createObjectStore('scripts', { keyPath: 'id' })
      req.onerror = () => fail(req.error)
      req.onsuccess = () => {
        req.result.onclose = () => (this.db = undefined)
        ok(req.result)
      }
    }).catch((error: unknown) => {
      this.db = undefined
      throw error
    })
    return this.db
  }

  async all(): Promise<Kept[]> {
    if (typeof indexedDB === 'undefined') return [...this.memory.values()]
    return done((await this.open()).transaction('scripts').objectStore('scripts').getAll() as IDBRequest<Kept[]>)
  }

  async put(script: Kept): Promise<void> {
    if (typeof indexedDB === 'undefined') this.memory.set(script.id, script)
    else await done((await this.open()).transaction('scripts', 'readwrite').objectStore('scripts').put(script))
  }

  async drop(id: string): Promise<void> {
    if (typeof indexedDB === 'undefined') this.memory.delete(id)
    else await done((await this.open()).transaction('scripts', 'readwrite').objectStore('scripts').delete(id))
  }
}

/** One script from one place keeps its id, so that bringing it in again updates it everywhere. */
async function idOf(origin: string): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(origin)))
  return `script:${[...digest.slice(0, 8)].map((b) => b.toString(16).padStart(2, '0')).join('')}`
}

const infoOf = ({ id, name, short, author, link, licence, version, made }: Kept): ScriptInfo => ({ id, name, short, author, link, licence, version, made })

/** Indicators that someone brought in, kept in this browser. The other half is `crates/server/src/scripts`. */
export class Shelf {
  private readonly drawer = new Drawer()
  private readonly heard = new Set<() => void>()
  /** Other tabs of this browser use the same scripts. */
  private readonly tabs = typeof BroadcastChannel === 'undefined' ? null : new BroadcastChannel('wickit-direct-scripts')
  private readonly site: TradingView
  private readonly reader: Reader

  constructor(site: TradingView, reader: Reader) {
    this.site = site
    this.reader = reader
    if (this.tabs) this.tabs.onmessage = () => this.tell()
  }

  onChange(fn: () => void): () => void {
    this.heard.add(fn)
    return () => this.heard.delete(fn)
  }

  private tell(): void {
    for (const fn of this.heard) fn()
  }

  private changed(): void {
    this.tabs?.postMessage(null)
    this.tell()
  }

  get fetching(): boolean {
    try {
      return localStorage.getItem(FETCHING) !== '0'
    } catch {
      return true
    }
  }

  set fetching(on: boolean) {
    try {
      localStorage.setItem(FETCHING, on ? '1' : '0')
    } catch {
      throw new DirectError(507, 'This browser does not let Wickit save anything.')
    }
  }

  private mayFetch(): void {
    if (!this.fetching) throw new DirectError(403, OFF)
  }

  async kept(): Promise<Kept[]> {
    const all = await this.drawer.all()
    return all.filter((s) => s.gone === undefined).sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()) || (a.id < b.id ? -1 : 1))
  }

  async list(): Promise<ScriptInfo[]> {
    return (await this.kept()).map(infoOf)
  }

  async get(id: string): Promise<Code & { made: number }> {
    const { name, author, link, made, source, libraries } = await this.one(id)
    return { id, name, author, link, made, source, libraries }
  }

  private async one(id: string): Promise<Kept> {
    const found = (await this.kept()).find((s) => s.id === id)
    if (!found) throw new DirectError(404, 'This script was removed.')
    return found
  }

  find(words: string) {
    this.mayFetch()
    return this.site.find(words)
  }

  async add(wanted: Wanted): Promise<ScriptInfo> {
    if ('source' in wanted) {
      // Only one that is there can be replaced.
      const before = wanted.id ? (await this.kept()).find((s) => s.id === wanted.id) : undefined
      const id = before?.id ?? (await idOf(`own ${crypto.randomUUID()}`))
      return this.keep(id, { part: '', name: '', author: before?.author ?? '', link: before?.link ?? '', version: '', source: wanted.source })
    }
    this.mayFetch()
    const found =
      'part' in wanted
        ? await this.site.byPart(wanted.part, wanted.author, wanted.link)
        : 'link' in wanted
          ? await this.site.byLink(wanted.link)
          : await this.site.byName(wanted.name)
    return this.keep(await idOf(found.part), found)
  }

  /** Gets the newest version from TradingView. Null when it is here already. */
  async renew(id: string): Promise<ScriptInfo | null> {
    this.mayFetch()
    const { origin, author, link, version, source } = await this.one(id)
    if (!origin) throw new DirectError(422, 'This code was pasted or changed here, so it has no newer version.')
    const found = await this.site.byPart(origin, author, link)
    return found.version === version && found.source === source ? null : this.keep(id, found)
  }

  async remove(id: string): Promise<void> {
    await this.drawer.put({ ...(await this.one(id)), gone: now() })
    this.changed()
  }

  async restore(id: string): Promise<void> {
    const found = (await this.drawer.all()).find((s) => s.id === id)
    if (!found) throw new DirectError(404, 'This script was removed.')
    const { gone: _, ...script } = found
    await this.drawer.put(script)
    this.changed()
  }

  /** Makes the scripts those of a copy. */
  async replaceAll(scripts: readonly Kept[]): Promise<void> {
    const ids = new Set(scripts.map((s) => s.id))
    for (const old of await this.kept()) if (!ids.has(old.id)) await this.drawer.put({ ...old, gone: now() })
    for (const script of scripts) await this.drawer.put(script)
    this.changed()
  }

  private async keep(id: string, found: Fetched): Promise<ScriptInfo> {
    const { source } = found
    if (new Blob([source]).size > MAX_SOURCE) throw new DirectError(422, 'This script is too long. The limit is 1 MB.')
    const all = await this.drawer.all()
    const here = all.filter((s) => s.gone === undefined)
    if (here.length >= MOST && here.every((s) => s.id !== id))
      throw new DirectError(422, `There is room for ${MOST} scripts. Remove one first.`)
    const libraries = await this.libraries(source)
    const learned = await this.reader.read({ id, name: found.name, author: found.author, link: found.link, source, libraries })
    if (!('meta' in learned)) throw new DirectError(422, problem(learned))
    const { name, short, credit } = learned.meta
    const script: Kept = {
      id,
      name,
      short,
      author: credit?.author ?? '',
      link: credit?.link ?? '',
      licence: credit?.licence ?? '',
      origin: found.part,
      version: found.version,
      // Pages tell versions apart by this.
      made: Math.max(now(), (all.find((s) => s.id === id)?.made ?? 0) + 1),
      source,
      libraries,
    }
    try {
      await this.drawer.put(script)
    } catch {
      throw new DirectError(507, 'This browser has no room left for the script.')
    }
    for (const old of all) if (old.gone !== undefined && old.gone < now() - KEPT) void this.drawer.drop(old.id).catch(() => {})
    this.changed()
    return infoOf(script)
  }

  /** The code of everything that a script builds on. */
  private async libraries(source: string): Promise<Record<string, string>> {
    const first = await this.reader.needs(source)
    if ('problem' in first) throw new DirectError(422, problem(first))
    const open = [...first.libraries]
    const have: Record<string, string> = {}
    for (let path = open.shift(); path !== undefined; path = open.shift()) {
      if (Object.hasOwn(have, path)) continue
      if (Object.keys(have).length === MAX_LIBRARIES) throw new DirectError(422, 'This script builds on too many libraries.')
      if (!this.fetching)
        throw new DirectError(422, `This script needs the library ${path}, and fetching from TradingView is switched off in Settings.`)
      const code = await this.site.library(path)
      const more = await this.reader.needs(code)
      if ('problem' in more) throw new DirectError(422, `The library ${path} cannot be read. ${problem(more)}.`)
      open.push(...more.libraries)
      have[path] = code
    }
    return have
  }
}
