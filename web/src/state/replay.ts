import { computed, effect, signal } from '@preact/signals'
import { feedId, pool } from '../data/market'
import { closedBy } from '../data/replay'
import { tfSeconds } from '../lib/timeframe'
import type { Series } from '../data/series'
import { activeChart } from './app'
import { tool } from './drawings'
import { showToast } from './ui'

/** The past, bar by bar. Every chart on the screen stops at the same moment, whatever its timeframe. */
export interface Replay {
  /** Only bars that had closed by this time are shown. */
  until: number
  playing: boolean
  /** Bars a second. */
  speed: Speed
}

export const SPEEDS = [1, 3, 10] as const
export type Speed = (typeof SPEEDS)[number]

export const replay = signal<Replay | null>(null)
/** The next press on a chart says where the replay starts. */
export const picking = signal(false)
export const replaying = computed(() => replay.value !== null)
export const replayedUntil = computed(() => replay.value?.until ?? Infinity)

const base = (): Series | undefined => {
  const c = activeChart.peek()
  return pool.get(feedId(c.symbol, c.ext), c.tf)
}

export function pickReplay(): void {
  tool.value = null
  if (replay.peek()) pause()
  picking.value = true
}

/** From the bar that begins at `time`, which is the last one to be seen. */
export function startReplay(time: number): void {
  picking.value = false
  moveReplay(time + tfSeconds(activeChart.peek().tf))
}

export function moveReplay(until: number): void {
  replay.value = { speed: 1, playing: false, ...replay.peek(), until }
}

export function endReplay(): void {
  picking.value = false
  replay.value = null
}

export function stepReplay(by: 1 | -1): void {
  const r = replay.peek()
  const s = base()
  if (!r || !s || s.state.peek() !== 'ready') return
  const next = s.bars[closedBy(s.bars, s.tf, r.until) - (by === 1 ? 0 : 2)]
  const until = next && next[0] + tfSeconds(s.tf)
  // The newest bar is still moving, so it cannot be shown as closed.
  if (until === undefined || (by === 1 && until > Date.now() / 1000 && next === s.bars.at(-1))) {
    if (by === 1) {
      pause()
      showToast('That was the newest closed bar.', { label: 'End replay', run: endReplay })
    }
    return
  }
  replay.value = { ...r, until }
}

export function playPause(): void {
  const r = replay.peek()
  if (r) replay.value = { ...r, playing: !r.playing }
}

function pause(): void {
  const r = replay.peek()
  if (r?.playing) replay.value = { ...r, playing: false }
}

export function nextSpeed(): void {
  const r = replay.peek()
  if (r) replay.value = { ...r, speed: SPEEDS[(SPEEDS.indexOf(r.speed) + 1) % SPEEDS.length]! }
}

const pace = computed(() => (replay.value?.playing ? replay.value.speed : 0))
effect(() => {
  if (!pace.value) return
  const timer = setInterval(() => stepReplay(1), 1000 / pace.value)
  return () => clearInterval(timer)
})
