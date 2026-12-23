import { signal } from '@preact/signals'
import type { Meta, Registry } from './types'
import { IndicatorEngine } from './wasm'
import address from './indicators.wasm?url'

export interface Indicators {
  engine: IndicatorEngine
  list: Meta[]
  sources: string[]
  find(kind: string): Meta | undefined
}

/** Null until the first chart or menu that needs indicators has loaded them. */
export const indicators = signal<Indicators | null>(null)
export const indicatorsError = signal('')
let loading: Promise<void> | null = null

export function loadIndicators(): Promise<void> {
  loading ??= load().catch(() => {
    indicatorsError.value = 'The indicators did not load. Check that Tailscale is connected on this device.'
    loading = null
  })
  return loading
}

async function load(): Promise<void> {
  const response = await fetch(address)
  if (!response.ok) throw new Error(String(response.status))
  const { instance } = await WebAssembly.instantiate(await response.arrayBuffer(), {})
  indicators.value = wrap(new IndicatorEngine(instance))
  indicatorsError.value = ''
}

export function wrap(engine: IndicatorEngine): Indicators {
  const { indicators: list, sources }: Registry = engine.registry()
  const byId = new Map(list.map((m) => [m.id, m]))
  return { engine, list, sources, find: (kind) => byId.get(kind) }
}
