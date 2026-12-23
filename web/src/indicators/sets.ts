import { newId, type ChartConfig } from '../lib/workspace'
import { MAX_INDICATORS, migrateIndicators, type IndicatorConfig } from './config'

/** Indicators with their settings under one name, to put on any chart. */
export interface IndicatorSet {
  id: string
  name: string
  indicators: IndicatorConfig[]
  split: Record<string, number>
  volume: boolean
}

export interface Sets {
  v: number
  sets: IndicatorSet[]
}

export const MOST_SETS = 50

type Obj = Record<string, unknown>
const obj = (x: unknown): Obj => (typeof x === 'object' && x !== null ? (x as Obj) : {})

export function migrateSets(raw: unknown): Sets {
  const src = obj(raw)
  const seen = new Set<string>()
  const sets = (Array.isArray(src['sets']) ? src['sets'] : []).flatMap((entry): IndicatorSet[] => {
    const s = obj(entry)
    const { id, name } = s
    if (typeof id !== 'string' || typeof name !== 'string' || !name.trim() || seen.has(id)) return []
    seen.add(id)
    const split = Object.entries(obj(s['split'])).filter((e): e is [string, number] => typeof e[1] === 'number' && e[1] > 0)
    return [{ ...s, id, name, indicators: migrateIndicators(s['indicators'], newId), split: Object.fromEntries(split), volume: s['volume'] !== false }]
  })
  return { ...src, v: Math.max(1, Number(src['v']) || 1), sets }
}

/** What a chart shows, as a set. One with the same name is replaced. */
export function withSet(all: Sets, name: string, chart: Pick<ChartConfig, 'indicators' | 'split' | 'volume'>): Sets {
  const same = all.sets.find((s) => s.name.toLowerCase() === name.toLowerCase())
  const { indicators, split, volume } = structuredClone({ indicators: chart.indicators, split: chart.split, volume: chart.volume })
  const set: IndicatorSet = { id: same?.id ?? newId(), name, indicators: indicators.slice(0, MAX_INDICATORS), split, volume }
  const sets = same ? all.sets.map((s) => (s === same ? set : s)) : [...all.sets, set]
  return { ...all, sets: sets.toSorted((a, b) => a.name.localeCompare(b.name)) }
}
