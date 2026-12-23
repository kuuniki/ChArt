import { equal as same } from '../lib/merge3'
import { MAX_BYTES, MAX_DRAWINGS } from './schema'
import type { Drawing } from './types'

export type ChangeReason =
  /** Mid-drag. Redraw, but do not save. */
  | 'preview'
  /** The user finished an edit. */
  | 'edit'
  | 'undo'
  | 'redo'
  /** Replaced from outside, for example by another device. Do not save it back. */
  | 'load'

export interface DrawingChange {
  readonly reason: ChangeReason
  readonly drawings: readonly Drawing[]
}

type List = readonly Drawing[]
const HISTORY = 100
const MERGE_MS = 1000

const encoder = new TextEncoder()
const sizes = new WeakMap<Drawing, number>()
function sizeOf(d: Drawing): number {
  let n = sizes.get(d)
  if (n === undefined) {
    n = encoder.encode(JSON.stringify(d)).length + 1
    sizes.set(d, n)
  }
  return n
}

/**
 * The drawings of one symbol. Several charts may share one store. Drawings and lists are never
 * mutated, so an undo step is just a reference to the earlier list.
 */
export class DrawingStore {
  private items: List
  private past: List[] = []
  private future: List[] = []
  private before: List | null = null
  private mergeKey = ''
  private mergeAt = 0
  private readonly listeners = new Set<(change: DrawingChange) => void>()

  constructor(drawings: List = []) {
    this.items = drawings
  }

  get drawings(): List {
    return this.items
  }
  get canUndo(): boolean {
    return this.past.length > 0
  }
  get canRedo(): boolean {
    return this.future.length > 0
  }

  get(id: string): Drawing | undefined {
    return this.items.find((d) => d.id === id)
  }

  /** What to save: a half-finished drag must not leak into it. */
  get settled(): List {
    return this.before ?? this.items
  }

  subscribe(fn: (change: DrawingChange) => void): () => void {
    this.listeners.add(fn)
    return () => void this.listeners.delete(fn)
  }

  /** False when the document is full. */
  add(d: Drawing): boolean {
    return this.edit([...this.items, d])
  }

  /** Edits with the same `mergeKey` within a second become one undo step (typing, dragging a colour). */
  update(id: string, patch: Partial<Omit<Drawing, 'id' | 'kind'>>, mergeKey = ''): boolean {
    const old = this.get(id)
    if (!old) return false
    const next = { ...old, ...patch }
    if (same(old, next)) return true
    return this.edit(this.items.map((d) => (d === old ? next : d)), mergeKey && `${id}:${mergeKey}`)
  }

  updateAll(patch: Pick<Partial<Drawing>, 'hidden' | 'locked'>): void {
    if (this.items.every((d) => same(d, { ...d, ...patch }))) return
    this.edit(this.items.map((d) => ({ ...d, ...patch })))
  }

  remove(id: string): void {
    if (this.get(id)) this.edit(this.items.filter((d) => d.id !== id))
  }

  clear(): void {
    if (this.items.length > 0) this.edit([])
  }

  /** Brings deleted drawings back, on top of what was drawn since. */
  putBack(gone: List): void {
    const missing = gone.filter((d) => !this.get(d.id))
    if (missing.length > 0) this.edit([...this.items, ...missing])
  }

  /** Shows a change without recording it. End with `settle` or `revert`. */
  preview(d: Drawing): void {
    this.before ??= this.items
    this.items = this.items.map((x) => (x.id === d.id ? d : x))
    this.emit('preview')
  }

  settle(): void {
    const { before, items } = this
    if (!before) return
    this.before = null
    if (same(before, items)) {
      this.items = before
      this.emit('preview')
      return
    }
    this.items = before
    if (!this.edit(items)) this.emit('preview')
  }

  revert(): void {
    if (!this.before) return
    this.items = this.before
    this.before = null
    this.emit('preview')
  }

  undo(): void {
    this.step(this.past, this.future, 'undo')
  }

  redo(): void {
    this.step(this.future, this.past, 'redo')
  }

  /** Takes over drawings from outside. Identical ones are ignored, so undo survives the echo of a save. */
  load(drawings: List): void {
    if (same(drawings, this.settled)) return
    this.before = null
    this.past = []
    this.future = []
    this.mergeKey = ''
    this.items = drawings
    this.emit('load')
  }

  private step(from: List[], to: List[], reason: 'undo' | 'redo'): void {
    this.revert()
    const next = from.pop()
    if (!next) return
    to.push(this.items)
    this.items = next
    this.mergeKey = ''
    this.emit(reason)
  }

  private edit(next: List, mergeKey = ''): boolean {
    this.revert()
    if (next.length > this.items.length && next.length > MAX_DRAWINGS) return false
    const total = (list: List) => list.reduce((n, d) => n + sizeOf(d), 200)
    if (total(next) > MAX_BYTES && total(next) > total(this.items)) return false
    const now = Date.now()
    const merge = mergeKey !== '' && mergeKey === this.mergeKey && now - this.mergeAt < MERGE_MS && this.past.length > 0
    if (!merge) {
      this.past.push(this.items)
      if (this.past.length > HISTORY) this.past.shift()
    }
    this.mergeKey = mergeKey
    this.mergeAt = now
    this.future = []
    this.items = next
    this.emit('edit')
    return true
  }

  private emit(reason: ChangeReason): void {
    const change = { reason, drawings: this.items }
    for (const fn of [...this.listeners]) fn(change)
  }
}
