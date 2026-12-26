import { computed, effect, signal } from '@preact/signals'
import { DrawingStore, readDrawing, type Drawing, type DrawingLayer, type Kind } from '../draw/index'
import { bumped } from '../lib/search'
import { activeChart, openDoc } from './app'
import { recentTools, setRecentTools } from './ui'

/** Drawings of one symbol as they are saved. The list may hold some that only a newer version can read. */
interface Saved {
  v: number
  drawings: { id: string }[]
}

function migrate(raw: unknown): Saved {
  const src = (typeof raw === 'object' && raw !== null ? raw : {}) as Partial<Saved>
  const seen = new Set<string>()
  const drawings = (Array.isArray(src.drawings) ? src.drawings : []).filter((d) => {
    if (typeof d?.id !== 'string' || seen.has(d.id)) return false
    seen.add(d.id)
    return true
  })
  return { ...src, v: Math.max(1, Number(src.v) || 1), drawings }
}

const stores = new Map<string, DrawingStore>()

/** One store per symbol, shared by every chart that shows it and saved as it changes. */
export function drawingsOf(symbol: string): DrawingStore {
  const known = stores.get(symbol)
  if (known) return known
  const doc = openDoc(`draw:${symbol}`, migrate)
  const store = new DrawingStore()
  stores.set(symbol, store)
  doc.value.subscribe((v) => store.load(v.drawings.map(readDrawing).filter((d): d is Drawing => d !== null)))
  store.subscribe(({ reason }) => {
    if (reason === 'preview' || reason === 'load') return
    doc.update((v) => ({ ...v, drawings: [...v.drawings.filter((d) => readDrawing(d) === null), ...store.settled] }))
  })
  return store
}

export const tool = signal<Kind | null>(null)
export const magnet = signal(false)

// The tools picked up, newest first. It is noted here because a phone takes its row of tools away the moment one is picked.
tool.subscribe((kind) => {
  if (kind) setRecentTools(bumped(recentTools.peek(), kind))
})

const layers = signal<ReadonlyMap<string, DrawingLayer>>(new Map())
export function addLayer(chart: string, layer: DrawingLayer): () => void {
  layers.value = new Map(layers.peek()).set(chart, layer)
  return () => {
    const next = new Map(layers.peek())
    if (next.get(chart) === layer) next.delete(chart)
    layers.value = next
  }
}
/** Buttons and keys act on the chart that was pressed last. */
export const activeLayer = computed(() => layers.value.get(activeChart.value.id) ?? null)
const aims = new Map<string, () => number | null>()
/** Lets the keyboard use the price under the mouse. */
export function addAim(chart: string, aim: () => number | null): () => void {
  aims.set(chart, aim)
  return () => {
    if (aims.get(chart) === aim) aims.delete(chart)
  }
}
export const aimedPrice = (): number | null => aims.get(activeChart.peek().id)?.() ?? null

effect(() => {
  const active = activeLayer.value
  for (const layer of layers.value.values()) if (layer !== active) layer.selectedId.value = null
})
