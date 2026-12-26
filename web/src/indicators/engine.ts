import { signal } from '@preact/signals'
import { DIRECT } from '../lib/direct'
import type { Code, Learned, Meta, Registry } from './types'
import { IndicatorEngine } from './wasm'
import address from './indicators.wasm?url'
import scriptsAddress from './scripts.wasm?url'

export interface Indicators {
  /** Wickit's own, then the scripts that are loaded. */
  list: Meta[]
  sources: string[]
  find(kind: string): Meta | undefined
  engine(kind: string): IndicatorEngine
}

interface Script {
  code: Code
  meta: Meta
  notes: string[]
  engine: IndicatorEngine
}

/** Null until the first chart or menu that needs indicators has loaded them. A new object whenever a script comes or goes. */
export const indicators = signal<Indicators | null>(null)
export const indicatorsError = signal('')
let loading: Promise<void> | null = null
let own: { engine: IndicatorEngine; list: Meta[]; sources: string[] } | null = null
const scripts = new Map<string, Script>()

export function loadIndicators(): Promise<void> {
  loading ??= load().catch(() => {
    indicatorsError.value = `The indicators did not load. Check ${DIRECT ? 'your connection' : 'that Tailscale is connected on this device'}.`
    loading = null
  })
  return loading
}

async function load(): Promise<void> {
  const { indicators: list, sources, engine } = await start(await compile(address))
  own = { engine, list, sources }
  indicatorsError.value = ''
  publish()
}

async function compile(url: string): Promise<WebAssembly.Module> {
  const response = await fetch(url)
  if (!response.ok) throw new Error(String(response.status))
  return WebAssembly.compile(await response.arrayBuffer())
}

async function start(module: WebAssembly.Module): Promise<Registry & { engine: IndicatorEngine }> {
  const engine = new IndicatorEngine(await WebAssembly.instantiate(module, {}))
  return { ...engine.registry(), engine }
}

function publish(): void {
  if (own) indicators.value = wrap(own.engine, own, scripts)
}

export function wrap(
  engine: IndicatorEngine,
  registry: { list: Meta[]; sources: string[] },
  more: ReadonlyMap<string, { meta: Meta; engine: IndicatorEngine }> = new Map(),
): Indicators {
  const list = [...registry.list, ...[...more.values()].map((s) => s.meta)]
  const byId = new Map(list.map((m) => [m.id, m]))
  return {
    list,
    sources: registry.sources,
    find: (kind) => byId.get(kind),
    engine: (kind) => more.get(kind)?.engine ?? engine,
  }
}

let runtime: Promise<WebAssembly.Module> | null = null

async function scriptEngine(): Promise<IndicatorEngine> {
  runtime ??= compile(scriptsAddress)
  runtime.catch(() => (runtime = null))
  return new IndicatorEngine(await WebAssembly.instantiate(await runtime, {}))
}

/** What the code of a script builds on. */
export async function librariesOf(source: string): Promise<ReturnType<IndicatorEngine['needs']>> {
  const engine = await scriptEngine()
  try {
    return engine.needs(source)
  } catch {
    return { line: 0, problem: 'This script is too large or too deeply nested to read' }
  }
}

/** Reads a script in an engine of its own, so that one that breaks takes nothing else with it. */
export async function readScript(code: Code): Promise<{ engine: IndicatorEngine; learned: Learned }> {
  const engine = await scriptEngine()
  try {
    return { engine, learned: engine.learn(code) }
  } catch {
    return { engine, learned: { line: 0, problem: 'This script is too large or too deeply nested to read' } }
  }
}

/** Makes a script an indicator like any other. */
export async function addScript(code: Code): Promise<Learned> {
  const { engine, learned } = await readScript(code)
  if ('meta' in learned) scripts.set(code.id, { code, engine, ...learned })
  else scripts.delete(code.id)
  publish()
  return learned
}

export function dropScript(id: string): void {
  if (scripts.delete(id)) publish()
}

export const notesOf = (kind: string): string[] => scripts.get(kind)?.notes ?? []

/** After a script broke its engine: the next one that uses it gets a new one. */
export async function restartScript(kind: string, broken: IndicatorEngine): Promise<void> {
  const script = scripts.get(kind)
  if (script?.engine !== broken) return
  const { engine, learned } = await readScript(script.code)
  if ('meta' in learned && scripts.get(kind) === script) script.engine = engine
}
