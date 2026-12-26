import { MOST_RIVALS, RIVAL_COLORS } from '../chart/rivals'
import { batch, computed, effect, signal, type Signal } from '@preact/signals'
import type { Me, Stranger } from '../account/types'
import { api, ApiError, whenSignedOut } from '../data/api'
import { SyncedDoc, type DocBackend } from '../data/doc'
import { infoOf, keepSymbols, loadProviders, startMarket } from '../data/market'
import { socket } from '../data/socket'
import {
  copyName,
  fillCharts,
  gridCount,
  migratePrefs,
  migrateWatchlists,
  migrateWorkspace,
  newId,
  newLayout,
  patchChart,
  type ChartConfig,
  type GridId,
  type Layout,
  type Links,
  type Prefs,
  type WatchList,
} from '../lib/workspace'
import type { Sort } from '../lib/watch'
import { freshIndicator, lineColors, MAX_INDICATORS, type IndicatorConfig } from '../indicators/config'
import type { Meta } from '../indicators/types'
import { showToast } from './ui'

const DEFAULT_SYMBOLS = ['BTC', 'ETH', 'SOL', 'XRP', 'ADA', 'DOGE'].map((b) => `coinbase:${b}-USD`)

const backend: DocBackend = {
  get: (key) => api.getState(key),
  put: (key, rev, value, keepalive) => api.putState(key, rev, value, keepalive),
}
const cache = {
  read: (key: string) => remembered(`wickit.doc.${key}`),
  write: (key: string, text: string) => {
    if (!leaving) localStorage.setItem(`wickit.doc.${key}`, text)
  },
}
function remembered(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    // Private browsing.
    return null
  }
}

/** Whose work this browser holds. Before there were accounts, it was always the owner's. */
const HOLDER = 'wickit.user'
/** Set when someone signed out here, so that Tailscale does not let them straight back in. */
const LEFT = 'wickit.left'
let leaving = false

/** Forgets everything this browser knows about the person who used it. */
function forget(): void {
  leaving = true
  try {
    for (const key of Object.keys(localStorage)) if (key.startsWith('wickit.')) localStorage.removeItem(key)
  } catch {
    // Then nothing was kept either.
  }
}

// Every document has its own shape; here they are only saved and fetched.
const docs = signal<ReadonlyMap<string, SyncedDoc<any>>>(new Map())
function makeDoc<T>(key: string, migrate: (raw: unknown) => T): SyncedDoc<T> {
  const doc = new SyncedDoc(key, migrate, backend, cache)
  docs.value = new Map(docs.peek()).set(key, doc)
  return doc
}
/** A document that is only needed once something shows it. Fetches it at once. */
export function openDoc<T>(key: string, migrate: (raw: unknown) => T): SyncedDoc<T> {
  const doc = makeDoc(key, migrate)
  void doc.pull().catch(() => {})
  return doc
}

export const watchDoc = makeDoc('watchlist', (raw) => migrateWatchlists(raw, DEFAULT_SYMBOLS))
const firstSymbols = (): string[] => watchDoc.value.peek().lists[0]?.symbols ?? DEFAULT_SYMBOLS
export const workDoc = makeDoc('workspace', (raw) => migrateWorkspace(raw, firstSymbols()))
export const prefsDoc = makeDoc('prefs', migratePrefs)

export const saveState = computed(() => {
  const all = [...docs.value.values()].map((d) => d.saving.value)
  return all.includes('failed') ? 'failed' : all.includes('saving') ? 'saving' : 'saved'
})

/** Kept on this device only: a phone and a PC look at different layouts at the same time. */
interface Device {
  layout: string
  list: string
  chart: Record<string, string>
  rail: boolean
  /** What the left column shows. */
  side: 'watchlist' | 'alerts'
  /** Alerts make a sound in this window. */
  sound: boolean
  /** The drawing tools are open. */
  draw: boolean
  /** The order the watchlist is shown in. The stored order stays as it was. */
  sort: Sort
}

function readDevice(): Device {
  const fallback: Device = { layout: '', list: '', chart: {}, rail: true, side: 'watchlist', sound: true, draw: !matchMedia('(max-width: 760px)').matches, sort: { by: 'own', back: false } }
  try {
    const saved = JSON.parse(localStorage.getItem('wickit.device') ?? '{}') as Partial<Device>
    return { ...fallback, ...saved, chart: { ...saved.chart } }
  } catch {
    return fallback
  }
}

export const device = signal<Device>(readDevice())
effect(() => {
  const text = JSON.stringify(device.value)
  if (leaving) return
  try {
    localStorage.setItem('wickit.device', text)
  } catch {
    // Private browsing: the choice lasts for this visit.
  }
})
const setDevice = (patch: Partial<Device>) => {
  device.value = { ...device.value, ...patch }
}
export const setSort = (sort: Sort) => setDevice({ sort })

export const layouts = computed(() => workDoc.value.value.layouts)
export const layout = computed<Layout>(
  () => layouts.value.find((l) => l.id === device.value.layout) ?? layouts.value[0]!,
)
export const shownCharts = computed(() => layout.value.charts.slice(0, gridCount(layout.value.grid)))
export const activeChart = computed<ChartConfig>(() => {
  const id = device.value.chart[layout.value.id]
  return shownCharts.value.find((c) => c.id === id) ?? shownCharts.value[0]!
})
export const maximised = signal<string | null>(null)
effect(() => {
  const id = maximised.value
  if (id && !shownCharts.value.some((c) => c.id === id)) maximised.value = null
})

export const lists = computed(() => watchDoc.value.value.lists)
export const watchlist = computed<WatchList>(
  () => lists.value.find((l) => l.id === device.value.list) ?? lists.value[0]!,
)
export const prefs = computed<Prefs>(() => prefsDoc.value.value)

export function selectChart(id: string): void {
  if (activeChart.peek().id === id) return
  setDevice({ chart: { ...device.peek().chart, [layout.peek().id]: id } })
}

export function stepChart(by: number): void {
  const charts = shownCharts.peek()
  const i = charts.indexOf(activeChart.peek()) + by
  const next = charts[(i + charts.length) % charts.length]
  if (next) selectChart(next.id)
}

export function selectLayout(id: string): void {
  batch(() => {
    maximised.value = null
    setDevice({ layout: id })
  })
}

export const toggleDraw = (): void => setDevice({ draw: !device.peek().draw })
export const showSide = (side: Device['side']): void => setDevice({ rail: true, side })
/** Shows this list in the left column, or closes the column when it is already there. */
export const toggleSide = (side: Device['side']): void => {
  const now = device.peek()
  setDevice({ rail: !(now.rail && now.side === side), side })
}
export const toggleSound = (): void => setDevice({ sound: !device.peek().sound })
export const selectList = (id: string): void => setDevice({ list: id })

function editLayout(id: string, change: (l: Layout) => Layout): void {
  workDoc.update((w) => ({ ...w, layouts: w.layouts.map((l) => (l.id === id ? change(l) : l)) }))
}

export function updateChart(chartId: string, patch: Partial<Omit<ChartConfig, 'id'>>): void {
  editLayout(layout.peek().id, (l) => patchChart(l, chartId, patch))
}

/** Draws another symbol over a chart. `find` names the chart's indicators, whose lines it should not look like. */
export function addRival(chartId: string, symbol: string, find?: (kind: string) => Meta | undefined): void {
  const chart = layout.peek().charts.find((c) => c.id === chartId)
  if (!chart || chart.symbol === symbol || chart.compare.some((r) => r.symbol === symbol)) return
  if (chart.compare.length >= MOST_RIVALS) return showToast(`One chart compares up to ${MOST_RIVALS + 1} symbols. Remove one first.`)
  const free = RIVAL_COLORS.filter((c) => chart.compare.every((r) => r.color !== c))
  const lines = find ? lineColors(chart.indicators, find) : new Set<string>()
  const color = free.find((c) => !lines.has(c)) ?? free[0]!
  updateChart(chartId, { compare: [...chart.compare, { symbol, color }] })
}

export function removeRival(chartId: string, symbol: string): void {
  const chart = layout.peek().charts.find((c) => c.id === chartId)
  if (chart) updateChart(chartId, { compare: chart.compare.filter((r) => r.symbol !== symbol) })
}

function editIndicators(chartId: string, change: (list: IndicatorConfig[]) => IndicatorConfig[]): void {
  editLayout(layout.peek().id, (l) => ({
    ...l,
    charts: l.charts.map((c) => (c.id === chartId ? { ...c, indicators: change(c.indicators) } : c)),
  }))
}

/** `find` names the indicators that are on the chart already, so that the new one gets a colour none of them has. */
export function addIndicator(chartId: string, meta: Meta, find?: (kind: string) => Meta | undefined): void {
  const chart = layout.peek().charts.find((c) => c.id === chartId)
  if (!chart) return
  if (chart.indicators.length >= MAX_INDICATORS) {
    showToast(`One chart holds ${MAX_INDICATORS} indicators. Remove one first.`)
    return
  }
  const taken = chart.compare.map((r) => r.color)
  editIndicators(chartId, (list) => [...list, freshIndicator(meta, list, newId(), find, taken)])
}

export function changeIndicator(chartId: string, id: string, patch: Partial<Omit<IndicatorConfig, 'id' | 'kind'>>): void {
  editIndicators(chartId, (list) => list.map((i) => (i.id === id ? { ...i, ...patch } : i)))
}

export function removeIndicator(chartId: string, id: string, label: string): void {
  const list = layout.peek().charts.find((c) => c.id === chartId)?.indicators ?? []
  const at = list.findIndex((i) => i.id === id)
  const gone = list[at]
  if (!gone) return
  editIndicators(chartId, (now) => now.filter((i) => i.id !== id))
  showToast(`Removed ${label}`, {
    label: 'Undo',
    run: () => editIndicators(chartId, (now) => (now.some((i) => i.id === id) ? now : now.toSpliced(at, 0, gone))),
  })
}

/** Gives every chart on screen the same indicators as this one. */
export function copyIndicators(chartId: string): void {
  const l = layout.peek()
  const from = l.charts.find((c) => c.id === chartId)
  if (!from) return
  const before = l.charts
  const shown = gridCount(l.grid)
  editLayout(l.id, (now) => ({
    ...now,
    charts: now.charts.map((c, i) =>
      c.id === chartId || i >= shown
        ? c
        : { ...c, indicators: structuredClone(from.indicators), split: { ...from.split }, volume: from.volume },
    ),
  }))
  showToast(`All ${shown} charts now have these indicators`, {
    label: 'Undo',
    run: () =>
      editLayout(l.id, (now) => ({
        ...now,
        charts: now.charts.map((c) => {
          const old = before.find((b) => b.id === c.id)
          return old ? { ...c, indicators: old.indicators, split: old.split, volume: old.volume } : c
        }),
      })),
  })
}

export function setGrid(grid: GridId): void {
  batch(() => {
    maximised.value = null
    editLayout(layout.peek().id, (l) => fillCharts({ ...l, grid }, watchlist.peek().symbols))
  })
}

export function toggleLink(key: keyof Links): void {
  editLayout(layout.peek().id, (l) => ({ ...l, link: { ...l.link, [key]: !l.link[key] } }))
}

export function addLayout(name: string): void {
  const made = newLayout(name, watchlist.peek().symbols)
  batch(() => {
    workDoc.update((w) => ({ ...w, layouts: [...w.layouts, made] }))
    selectLayout(made.id)
  })
}

export function renameLayout(id: string, name: string): void {
  editLayout(id, (l) => ({ ...l, name }))
}

export function duplicateLayout(id: string): void {
  const source = layouts.peek().find((l) => l.id === id)
  if (!source) return
  const made: Layout = {
    ...structuredClone(source),
    id: newId(),
    name: copyName(source.name, layouts.peek().map((l) => l.name)),
  }
  made.charts = made.charts.map((c) => ({ ...c, id: newId() }))
  batch(() => {
    workDoc.update((w) => {
      const at = w.layouts.findIndex((l) => l.id === id) + 1
      return { ...w, layouts: [...w.layouts.slice(0, at), made, ...w.layouts.slice(at)] }
    })
    selectLayout(made.id)
  })
}

export function deleteLayout(id: string): void {
  const all = layouts.peek()
  const at = all.findIndex((l) => l.id === id)
  const gone = all[at]
  if (!gone || all.length < 2) return
  const wasActive = layout.peek().id === id
  batch(() => {
    if (wasActive) selectLayout((all[at + 1] ?? all[at - 1])!.id)
    workDoc.update((w) => ({ ...w, layouts: w.layouts.filter((l) => l.id !== id) }))
  })
  showToast(`Deleted “${gone.name}”`, {
    label: 'Undo',
    run: () =>
      batch(() => {
        workDoc.update((w) => ({ ...w, layouts: [...w.layouts.slice(0, at), gone, ...w.layouts.slice(at)] }))
        if (wasActive) selectLayout(id)
      }),
  })
}

function editList(id: string, change: (l: WatchList) => WatchList): void {
  watchDoc.update((w) => ({ ...w, lists: w.lists.map((l) => (l.id === id ? change(l) : l)) }))
}

export function setListSymbols(id: string, symbols: string[]): void {
  editList(id, (l) => ({ ...l, symbols }))
}

/** Shows the symbol before or after this one in the watchlist. */
export function stepSymbol(by: number): void {
  const { symbols } = watchlist.peek()
  if (symbols.length === 0) return
  const { id, symbol } = activeChart.peek()
  const at = symbols.indexOf(symbol)
  const next = at < 0 ? (by > 0 ? 0 : symbols.length - 1) : (at + by + symbols.length) % symbols.length
  updateChart(id, { symbol: symbols[next]! })
}

export function toggleInList(symbol: string): void {
  const l = watchlist.peek()
  setListSymbols(l.id, l.symbols.includes(symbol) ? l.symbols.filter((s) => s !== symbol) : [...l.symbols, symbol])
}

export function removeFromList(symbol: string): void {
  const l = watchlist.peek()
  const at = l.symbols.indexOf(symbol)
  if (at < 0) return
  setListSymbols(l.id, l.symbols.filter((s) => s !== symbol))
  showToast(`Removed ${infoLabel(symbol)}`, {
    label: 'Undo',
    run: () =>
      editList(l.id, (now) =>
        now.symbols.includes(symbol)
          ? now
          : { ...now, symbols: [...now.symbols.slice(0, at), symbol, ...now.symbols.slice(at)] },
      ),
  })
}

function infoLabel(symbol: string): string {
  const info = infoOf(symbol).peek()
  return info ? `${info.base}/${info.quote}` : symbol.slice(symbol.indexOf(':') + 1)
}

export function addList(name: string): void {
  const made: WatchList = { id: newId(), name, symbols: [] }
  batch(() => {
    watchDoc.update((w) => ({ ...w, lists: [...w.lists, made] }))
    selectList(made.id)
  })
}

export const renameList = (id: string, name: string): void => editList(id, (l) => ({ ...l, name }))

export function deleteList(id: string): void {
  const all = lists.peek()
  const at = all.findIndex((l) => l.id === id)
  const gone = all[at]
  if (!gone || all.length < 2) return
  watchDoc.update((w) => ({ ...w, lists: w.lists.filter((l) => l.id !== id) }))
  showToast(`Deleted “${gone.name}”`, {
    label: 'Undo',
    run: () =>
      batch(() => {
        watchDoc.update((w) => ({ ...w, lists: [...w.lists.slice(0, at), gone, ...w.lists.slice(at)] }))
        selectList(id)
      }),
  })
}

export const setPrefs = (patch: Partial<Prefs>): void => prefsDoc.update((p) => ({ ...p, ...patch }))

export type Boot =
  | { phase: 'loading' }
  | { phase: 'ready' }
  | { phase: 'signin'; stranger: Stranger; problem: string }
  | { phase: 'blocked'; message: string }
export const boot = signal<Boot>({ phase: 'loading' })
/** Null until the server has said who this is. */
export const me = signal<Me | null>(null)

/** The first visit picks major pairs from whichever sources this server really has. */
async function seedFirstVisit(): Promise<void> {
  const picks = await Promise.all(
    ['BTC', 'ETH', 'SOL', 'XRP', 'ADA', 'DOGE'].map(async (base) => {
      const hits = (await api.symbols(base, 20)).filter((s) => s.base === base)
      return (hits.find((s) => s.quote === 'USD') ?? hits[0])?.id
    }),
  )
  const symbols = picks.filter((s): s is string => Boolean(s))
  if (symbols.length === 0) return
  batch(() => {
    watchDoc.seed(migrateWatchlists(null, symbols))
    workDoc.seed(migrateWorkspace(null, symbols))
  })
}

async function syncDocs(): Promise<void> {
  const first = watchDoc.pull()
  // An empty workspace starts with symbols from the watchlist, so on a new device that one has to be here.
  if (!watchDoc.rev) await first
  await Promise.all([first, workDoc.pull(), prefsDoc.pull()])
}

const FORGETFUL = 'You got in, but this browser did not keep it. Allow cookies for Wickit and use the address that starts with https.'

/** Who this is. Null when they have to sign in first. `after` is true when they just did. */
async function whoIsHere(after: boolean): Promise<Me | null> {
  try {
    return await api.me()
  } catch (error) {
    if (!(error instanceof ApiError) || error.status !== 401) throw error
    const stranger = error.body as Stranger
    // Someone whom Tailscale vouches for has nothing to do. The first one is asked, as they become the owner.
    if (!after && stranger.vouched && !stranger.fresh && !remembered(LEFT)) {
      if (await api.enterWithTailscale().catch(() => null)) return whoIsHere(true)
    }
    boot.value = { phase: 'signin', stranger, problem: after ? FORGETFUL : '' }
    return null
  }
}

/** False when this browser held the work of someone else. It is gone then, and the page has to start again. */
function takeOver(id: number): boolean {
  const clean = Number(remembered(HOLDER) ?? 1) === id || (workDoc.rev === 0 && watchDoc.rev === 0)
  if (!clean) forget()
  try {
    localStorage.setItem(HOLDER, String(id))
    localStorage.removeItem(LEFT)
  } catch {
    // Private browsing.
  }
  return clean
}

export async function start(after = false): Promise<void> {
  boot.value = { phase: 'loading' }
  try {
    const person = await whoIsHere(after)
    if (!person) return
    if (!takeOver(person.id)) return location.reload()
    me.value = person
    await syncDocs()
    if (watchDoc.rev === 0 && workDoc.rev === 0) await seedFirstVisit().catch(() => {})
  } catch (error) {
    const refused = error instanceof ApiError && (error.status === 401 || error.status === 403)
    const cached = workDoc.rev > 0
    if (refused || !cached) {
      boot.value = { phase: 'blocked', message: error instanceof Error ? error.message : 'Wickit could not start.' }
      return
    }
  }
  boot.value = { phase: 'ready' }
  if (!started) {
    started = true
    startMarket(
      (key, rev) => docs.peek().get(key)?.noticed(rev),
      () => {
        for (const d of docs.peek().values()) void (d.dirty ? d.flush() : d.pull()).catch(() => {})
      },
    )
    // Pages that iOS closes never run timers again, so unsaved work goes out as they hide.
    document.addEventListener('visibilitychange', () => {
      if (document.hidden && boot.peek().phase === 'ready') for (const d of docs.peek().values()) void d.flush(true)
    })
    whenSignedOut(() => void lookAgain())
    socket.onRefused((told) => {
      if (told) signedOutHere()
      else void lookAgain()
    })
    void loadProviders()
  }
}

/** After someone got in on the page to sign in. */
export function entered(): void {
  try {
    localStorage.removeItem(LEFT)
  } catch {
    // Private browsing.
  }
  if (started) location.reload()
  else void start(true)
}

let looking = false
/** The server refused something. Finds out whether this browser is still signed in. */
async function lookAgain(): Promise<void> {
  if (looking || leaving) return
  looking = true
  try {
    await api.me()
  } catch (error) {
    // Unsaved work stays for when the same person comes back. Tailscale may let them in without a word.
    if (error instanceof ApiError && error.status === 401) location.reload()
  } finally {
    looking = false
  }
}

/** Someone ended the session of this browser from another device, so nothing of theirs may stay. */
function signedOutHere(): void {
  if (leaving) return
  forget()
  try {
    localStorage.setItem(LEFT, '1')
  } catch {
    // Private browsing.
  }
  location.reload()
}

/** `how` tells the server. */
export async function signOut(how: () => Promise<void> = api.signOut): Promise<void> {
  const unsaved = [...docs.peek().values()].filter((d) => d.dirty).map((d) => d.flush())
  await Promise.race([Promise.allSettled(unsaved), new Promise((done) => setTimeout(done, 3000))])
  await how()
  socket.stop()
  signedOutHere()
}
let started = false

/** Symbols whose prices something on screen is showing, apart from the charts and the watchlist. */
const extraQuotes = signal<readonly (readonly string[])[]>([])

/** Asks for the prices of these symbols until the answer is called. */
export function wantQuotes(symbols: readonly string[]): () => void {
  extraQuotes.value = [...extraQuotes.peek(), symbols]
  return () => {
    extraQuotes.value = extraQuotes.peek().filter((s) => s !== symbols)
  }
}

/** Which symbols need quotes right now; `listVisible` is false while no watchlist is on screen. */
export function trackQuotes(listVisible: Signal<boolean>): () => void {
  let sent = ''
  return effect(() => {
    if (boot.value.phase !== 'ready') return
    const wanted = new Set(shownCharts.value.map((c) => c.symbol))
    if (listVisible.value) for (const s of watchlist.value.symbols) wanted.add(s)
    for (const some of extraQuotes.value) for (const s of some) wanted.add(s)
    const symbols = [...wanted].sort()
    const key = symbols.join('\n')
    if (key === sent) return
    sent = key
    socket.setQuotes(symbols)
  })
}

effect(() => {
  const ids = new Set<string>()
  for (const l of lists.value) for (const s of l.symbols) ids.add(s)
  for (const l of layouts.value) for (const c of l.charts) ids.add(c.symbol)
  for (const id of ids) infoSeen(id)
  keepSymbols([...ids])
})
function infoSeen(id: string): void {
  // Reading the signal makes the cache rewrite itself once the lookup lands. Only for visible ones.
  if (boot.value.phase === 'ready' && (shownCharts.value.some((c) => c.symbol === id) || watchlist.value.symbols.includes(id)))
    void infoOf(id).value
}
