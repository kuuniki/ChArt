import { batch, signal } from '@preact/signals'
import { api, ApiError } from '../data/api'
import { socket } from '../data/socket'
import { addScript, dropScript, indicators, indicatorsError, loadIndicators } from '../indicators/engine'
import type { ScriptInfo, Wanted } from '../indicators/types'
import { activeChart, addIndicator, layout } from './app'
import { overlay, showToast } from './ui'

/** Indicators made of TradingView scripts: the server keeps them, and each page runs the ones that its charts use. */

export const isScript = (kind: string): boolean => kind.startsWith('script:')

/** Null until the server has answered. */
export const scripts = signal<ScriptInfo[] | null>(null)
export const scriptsError = signal('')
/** Whether the server may ask TradingView. */
export const fetching = signal(true)
/** Why a script that a chart uses does not run, by its id. */
export const troubles = signal<Readonly<Record<string, string>>>({})

export const REMOVED = 'Removed from Wickit'
const reason = (error: unknown): string => (error instanceof Error ? error.message : 'Wickit did not answer.')

/** Also of scripts that have been removed since. */
const names = new Map<string, Pick<ScriptInfo, 'name' | 'short'>>()
export const nameOf = (id: string): Pick<ScriptInfo, 'name' | 'short'> => names.get(id) ?? { name: 'TradingView indicator', short: 'TradingView indicator' }

/** What this page needs, and when the code of those that run was saved. */
const wanted = new Set<string>()
const running = new Map<string, number>()
const coming = new Map<string, Promise<void>>()

function trouble(id: string, why: string | null): void {
  const { [id]: before, ...rest } = troubles.peek()
  if (why !== null) troubles.value = { ...rest, [id]: why }
  else if (before !== undefined) troubles.value = rest
}

let asked = 0
export async function loadScripts(): Promise<void> {
  const mine = ++asked
  try {
    const found = await api.scripts()
    if (mine !== asked) return
    for (const s of found.scripts) names.set(s.id, s)
    batch(() => {
      scripts.value = found.scripts
      fetching.value = found.fetching
      scriptsError.value = ''
    })
    for (const id of wanted) check(id)
  } catch (error) {
    if (mine === asked) scriptsError.value = reason(error)
  }
}

/** Follows the list: gets what is new or changed, stops what was removed. */
function check(id: string): void {
  const list = scripts.peek()
  if (!list) return void bring(id)
  const info = list.find((s) => s.id === id)
  if (!info) {
    running.delete(id)
    dropScript(id)
    trouble(id, REMOVED)
  } else if (running.get(id) !== info.made) void bring(id)
}

function bring(id: string): Promise<void> {
  const job = coming.get(id) ?? get(id).finally(() => coming.delete(id))
  coming.set(id, job)
  return job
}

async function get(id: string): Promise<void> {
  try {
    const { made, ...code } = await api.script(id)
    const learned = await addScript(code)
    if ('meta' in learned) running.set(id, made)
    trouble(id, 'meta' in learned ? null : `${learned.problem} (line ${learned.line}).`)
  } catch (error) {
    // One that already runs goes on.
    if (!running.has(id)) trouble(id, reason(error))
    return
  }
  // It was replaced while the older code was on its way.
  const now = scripts.peek()?.find((s) => s.id === id)
  if (now && now.made > running.get(id)!) await get(id)
}

/** For the indicators of a chart. */
export function needScripts(kinds: readonly string[]): void {
  for (const kind of kinds) {
    if (!isScript(kind) || wanted.has(kind)) continue
    wanted.add(kind)
    check(kind)
  }
}

/** Puts a script on a chart. False when it does not run, which the person is told. */
export async function showScript(id: string, chart = activeChart.peek().id): Promise<boolean> {
  wanted.add(id)
  await Promise.all([loadIndicators(), running.has(id) ? null : bring(id)])
  const meta = indicators.peek()?.find(id)
  if (!meta) {
    showToast(troubles.peek()[id] ?? (indicatorsError.peek() || 'This indicator did not load.'))
    return false
  }
  // The other indicators there are named, so that the script's lines keep to colours none of them has.
  addIndicator(chart, meta, (kind) => indicators.peek()?.find(kind))
  return true
}

/** The newest use of a script on a chart, to go to its settings. */
function openSettingsOf(chart: string, kind: string): void {
  const config = layout.peek().charts.find((c) => c.id === chart)?.indicators.findLast((i) => i.kind === kind)
  if (config) overlay.value = { kind: 'indicator', chart, id: config.id, back: false }
}

/** Brings one in and puts it on the chart, then gets out of the way. */
async function showAtOnce(info: ScriptInfo): Promise<void> {
  const chart = activeChart.peek().id
  if (!(await showScript(info.id, chart))) return
  const now = overlay.peek()
  if (now?.kind === 'import' || now?.kind === 'code') overlay.value = null
  showToast(`Added ${info.name}`, { label: 'Settings', run: () => openSettingsOf(chart, info.id) })
}

export interface Job {
  key: string
  wanted: Wanted
  /** What happens when it is there: only kept, put on the chart, or put on the chart and the sheet closed. */
  show: 'no' | 'chart' | 'close'
  state: 'waiting' | 'busy' | 'done' | 'failed'
  /** What went wrong, and whether it may work another time. */
  why: string
  passing: boolean
  script: ScriptInfo | null
}

/** Everything that was asked for since the sheet opened. The work goes on when the sheet closes. */
export const jobs = signal<Job[]>([])
let working = false

const change = (key: string, patch: Partial<Job>): void => {
  jobs.value = jobs.peek().map((j) => (j.key === key ? { ...j, ...patch } : j))
}

export async function bringIn(list: Pick<Job, 'key' | 'wanted'>[], show: Job['show']): Promise<void> {
  const known = new Set(jobs.peek().flatMap((j) => (j.state === 'failed' ? [] : [j.key])))
  const fresh = list.filter((w) => !known.has(w.key))
  if (!fresh.length) return
  const again = new Set(fresh.map((w) => w.key))
  const made = fresh.map((w): Job => ({ ...w, show, state: 'waiting', why: '', passing: false, script: null }))
  // One that is tried again keeps its place.
  const kept = jobs.peek().map((j) => (again.has(j.key) ? made.find((m) => m.key === j.key)! : j))
  jobs.value = [...kept, ...made.filter((m) => !kept.includes(m))]
  if (working) return
  working = true
  try {
    for (;;) {
      const next = jobs.peek().find((j) => j.state === 'waiting')
      if (!next) break
      change(next.key, { state: 'busy' })
      try {
        const { script } = await api.addScript(next.wanted)
        change(next.key, { state: 'done', script })
        await loadScripts()
        if (next.show === 'close' && jobs.peek().length === 1) await showAtOnce(script)
        else if (next.show !== 'no') await showScript(script.id)
      } catch (error) {
        const passing = !(error instanceof ApiError) || error.status === 0 || error.status >= 500
        change(next.key, { state: 'failed', why: reason(error), passing })
      }
    }
  } finally {
    working = false
  }
}

/** Code that was typed and not saved, by the script it belongs to. Empty for a new one. */
export const codeDrafts = new Map<string, string>()

export function forgetJobs(): void {
  jobs.value = jobs.peek().filter((j) => j.state === 'waiting' || j.state === 'busy')
}

/** Saves pasted or edited code. Returns what is wrong with it. */
export async function saveCode(source: string, id: string | null): Promise<string | null> {
  try {
    const { script } = await api.addScript({ source, ...(id ? { id } : {}) })
    await loadScripts()
    if (!id) await showAtOnce(script)
    return null
  } catch (error) {
    return reason(error)
  }
}

/** Gets the newest version from TradingView. Charts and alerts go over to it. */
export async function renewScript({ id, name }: ScriptInfo): Promise<void> {
  try {
    const { script } = await api.renewScript(id)
    if (script) await loadScripts()
    showToast(script ? `${script.name} is now version ${script.version}` : `This is the newest version of ${name}`)
  } catch (error) {
    showToast(reason(error))
  }
}

export async function removeScript({ id, name }: ScriptInfo): Promise<void> {
  const before = scripts.peek()
  scripts.value = before?.filter((s) => s.id !== id) ?? null
  try {
    await api.removeScript(id)
  } catch (error) {
    scripts.value = before
    showToast(reason(error))
    return
  }
  const back = () => api.restoreScript(id).then(loadScripts, (error: unknown) => showToast(reason(error)))
  showToast(`Removed ${name} from Wickit`, { label: 'Undo', run: () => void back() })
  await loadScripts()
}

export async function setFetching(on: boolean): Promise<void> {
  fetching.value = on
  try {
    await api.setFetching(on)
  } catch (error) {
    fetching.value = !on
    showToast(reason(error))
  }
}

let started = false
export function startScripts(): void {
  if (started) return
  started = true
  socket.onMessage((msg) => {
    if (msg.type === 'scripts') void loadScripts()
  })
  socket.onOpen(() => void loadScripts())
  void loadScripts()
}
