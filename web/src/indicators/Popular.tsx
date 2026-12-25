import { computed } from '@preact/signals'
import { bringIn, jobs, scripts } from '../state/scripts'
import popularList from './popular.json'

/** One of the popular indicators, as collected from TradingView and tested to run here. */
export interface Popular {
  rank: number
  name: string
  author: string
  part: string
  link: string
  /** The lists it is in: week, month, year and all, the top 100 of each. `fill` is only in the 500. */
  periods: string[]
}

const LIST = popularList as Popular[]

const LISTS = [
  { key: 'week', label: 'Last week', pick: (p: Popular) => p.periods.includes('week') },
  { key: 'month', label: 'Last month', pick: (p: Popular) => p.periods.includes('month') },
  { key: 'year', label: 'Last year', pick: (p: Popular) => p.periods.includes('year') },
  { key: 'all', label: 'All time', pick: (p: Popular) => p.periods.includes('all') },
  { key: 'every', label: 'All 500', pick: () => true },
] as const

/** Links of the scripts that are here already. */
const here = computed(() => new Set((scripts.value ?? []).map((s) => s.link)))
/** Popular ones that are still waiting or being fetched. */
const pending = computed(() => jobs.value.filter((j) => 'part' in j.wanted && (j.state === 'waiting' || j.state === 'busy')).length)
/** Popular ones that did not come in, kept until they are tried again. */
const failed = computed(() => jobs.value.filter((j) => 'part' in j.wanted && j.state === 'failed'))

/** Brings in whole lists of popular indicators. Those already here are skipped. */
export function PopularBlock() {
  const have = here.value
  const left = pending.value
  const missing = (pick: (p: Popular) => boolean) => LIST.filter((p) => pick(p) && !have.has(p.link))
  const bring = (pick: (p: Popular) => boolean) => {
    const list = missing(pick)
    if (!list.length) return
    void bringIn(
      list.map((p) => ({ key: p.link, wanted: { part: p.part, author: p.author, link: p.link } })),
      'no',
    )
  }
  return (
    <section class="popular" aria-labelledby="popular-title">
      <h3 id="popular-title">Popular on TradingView</h3>
      <p class="popular-intro">
        {LIST.length} open indicators that run here. Each button brings in one list. Scripts already here are skipped.
      </p>
      <div class="popular-lists">
        {LISTS.map((l) => {
          const n = missing(l.pick).length
          return (
            <button key={l.key} type="button" class="popular-list" disabled={n === 0} onClick={() => bring(l.pick)}>
              <b>{l.label}</b>
              <small>{n > 0 ? `${n} to bring in` : 'All here'}</small>
            </button>
          )
        })}
      </div>
      {left > 0 && (
        <p class="popular-status" role="status">
          <i class="spinner" aria-hidden="true" /> Bringing in {left} more
        </p>
      )}
      {failed.value.length > 0 && (
        <div class="popular-failed" role="alert">
          <p class="bad">
            {failed.value.length} did not come in. Press its list again to try those once more.
          </p>
          <ul>
            {failed.value.slice(0, 6).map((j) => (
              <li key={j.key}>
                <b>{LIST.find((p) => p.link === j.key)?.name ?? j.key}</b>
                <small>{j.why}</small>
              </li>
            ))}
          </ul>
          {failed.value.length > 6 && <small>and {failed.value.length - 6} more</small>}
        </div>
      )}
    </section>
  )
}
