import type { SyncedDoc } from '../data/doc'
import { migrateSets, MOST_SETS, withSet, type IndicatorSet, type Sets } from '../indicators/sets'
import { activeChart, openDoc, updateChart } from './app'
import { showToast } from './ui'

let doc: SyncedDoc<Sets> | null = null
/** Fetched when something first asks for them. */
export const setsDoc = (): SyncedDoc<Sets> => (doc ??= openDoc('sets', migrateSets))

export function saveSet(name: string): void {
  const { value } = setsDoc()
  const had = value.peek().sets.some((s) => s.name.toLowerCase() === name.toLowerCase())
  if (!had && value.peek().sets.length >= MOST_SETS) return showToast(`There is room for ${MOST_SETS} sets. Remove one first.`)
  setsDoc().update((all) => withSet(all, name, activeChart.peek()))
  showToast(had ? `Replaced the set ${name}` : `Saved the set ${name}`)
}

/** Takes the place of the indicators that the active chart has now. */
export function applySet(set: IndicatorSet): void {
  const chart = activeChart.peek()
  const { id, indicators, split, volume } = chart
  const fresh = structuredClone(set)
  updateChart(id, { indicators: fresh.indicators, split: fresh.split, volume: fresh.volume })
  showToast(`This chart has the set ${set.name}`, { label: 'Undo', run: () => updateChart(id, { indicators, split, volume }) })
}

export function removeSet(set: IndicatorSet): void {
  setsDoc().update((all) => ({ ...all, sets: all.sets.filter((s) => s.id !== set.id) }))
  const back = () =>
    setsDoc().update((all) => ({ ...all, sets: [...all.sets.filter((s) => s.id !== set.id), set].toSorted((a, b) => a.name.localeCompare(b.name)) }))
  showToast(`Removed the set ${set.name}`, { label: 'Undo', run: back })
}
