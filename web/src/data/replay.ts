import { computed, signal, type ReadonlySignal } from '@preact/signals'
import { lowerBound } from '../lib/bars'
import { tfSeconds, type Timeframe } from '../lib/timeframe'
import type { BarTuple } from '../lib/types'
import type { BarSource, LoadState, OlderState, Reach, Series, SeriesListener } from './series'

/** Bars before the moment that is replayed, so that indicators have something to start from. */
const RUN_UP = 300
/** Up to this many new bars are drawn one by one; more is faster in one go. */
const STEPS = 60

/** How many bars had closed at `until`. A bar that was still moving would give away what comes next. */
export const closedBy = (bars: readonly BarTuple[], tf: Timeframe, until: number): number =>
  lowerBound(bars, until - tfSeconds(tf) + 1)

/** The bars of a series up to a moment in the past. */
export class Cut implements BarSource {
  readonly symbol: string
  readonly tf: Timeframe
  bars: BarTuple[] = []
  readonly partialFrom = Infinity
  readonly partial = signal(false)
  readonly older: ReadonlySignal<OlderState>
  readonly state: ReadonlySignal<LoadState>
  private readonly base: Series
  private readonly until: ReadonlySignal<number>
  private readonly reaching = signal(false)
  private readonly listeners = new Set<SeriesListener>()
  private readonly stop: (() => void)[]

  constructor(base: Series, until: ReadonlySignal<number>) {
    this.base = base
    this.symbol = base.symbol
    this.tf = base.tf
    this.until = until
    this.older = base.older
    this.state = computed(() => (base.state.value === 'ready' && this.reaching.value ? 'loading' : base.state.value))
    this.stop = [
      base.listen({
        onChange: (from) => {
          if (this.closed() > lowerBound(base.bars, from)) this.take(true)
        },
        onRebuild: () => this.take(true),
      }),
      base.state.subscribe(() => this.look()),
      until.subscribe(() => this.look()),
    ]
  }

  get error(): string {
    return this.base.error
  }

  get needsKeys(): boolean {
    return this.base.needsKeys
  }

  listen(l: SeriesListener): () => void {
    this.listeners.add(l)
    return () => this.listeners.delete(l)
  }

  refresh(): Promise<void> {
    return this.base.refresh()
  }

  loadOlder(): Promise<void> {
    return this.base.loadOlder()
  }

  ensure(count: number): void {
    this.base.ensure(count + this.base.bars.length - this.bars.length)
  }

  reach(time: number): Promise<Reach> {
    return this.base.reach(time)
  }

  close(): void {
    for (const fn of this.stop) fn()
    this.listeners.clear()
  }

  private closed(): number {
    return closedBy(this.base.bars, this.tf, this.until.peek())
  }

  private look(): void {
    if (this.base.state.peek() !== 'ready') return
    const from = this.until.peek() - RUN_UP * tfSeconds(this.tf)
    const first = this.base.bars[0]
    if (first && first[0] > from && this.base.older.peek() !== 'end' && this.closed() < RUN_UP && !this.reaching.peek()) {
      this.reaching.value = this.closed() === 0
      void this.base.reach(from).finally(() => {
        this.reaching.value = false
        this.take(false)
      })
    }
    this.take(false)
  }

  private take(all: boolean): void {
    const count = this.closed()
    const had = this.bars.length
    if (!all && count === had) return
    if (!all && had > 0 && count > had && count - had <= STEPS) {
      this.bars.push(...this.base.bars.slice(had, count))
      for (const l of this.listeners) l.onChange(this.bars[had]![0])
      return
    }
    this.bars = this.base.bars.slice(0, count)
    for (const l of this.listeners) l.onRebuild(had === 0 ? 'replace' : 'prepend')
  }
}
