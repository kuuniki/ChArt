import type { Stored } from '../lib/types'
import { DirectError } from './errors'

/** Not `wickit.`, which the app forgets when someone signs out. */
const PREFIX = 'wickit-direct.state.'
const MAX_BYTES = 256 * 1024

type Notice = (key: string, rev: number) => void

export const isKey = (key: string): boolean => /^[A-Za-z0-9][\w:./-]{0,120}$/.test(key)

/** The server's `state` table, in local storage. Tabs of one browser see each other's saves. */
export class StateStore {
  private readonly notices = new Set<Notice>()
  /** Used when the browser refuses local storage. */
  private readonly fallback = new Map<string, string>()

  constructor() {
    if (typeof window === 'undefined') return
    // Fires in the other tabs only.
    window.addEventListener('storage', (e) => {
      if (e.storageArea !== localStorage || !e.key?.startsWith(PREFIX)) return
      const key = e.key.slice(PREFIX.length)
      this.tell(key, this.get(key).rev)
    })
  }

  onSaved(fn: Notice): () => void {
    this.notices.add(fn)
    return () => this.notices.delete(fn)
  }

  private tell(key: string, rev: number): void {
    for (const fn of this.notices) fn(key, rev)
  }

  get(key: string): Stored {
    if (!isKey(key)) throw new DirectError(404, 'There is no saved item with that name.')
    let text: string | null = null
    try {
      text = localStorage.getItem(PREFIX + key)
    } catch {
      // Falls through to memory.
    }
    text ??= this.fallback.get(key) ?? null
    if (text === null) return { rev: 0, value: null }
    try {
      const { rev, value } = JSON.parse(text) as Stored
      return typeof rev === 'number' ? { rev, value: value ?? null } : { rev: 0, value: null }
    } catch {
      return { rev: 0, value: null }
    }
  }

  /**
   * Returns the new revision, or the current state when `rev` is out of date.
   * Synchronous, so a closing page can save.
   */
  put(key: string, rev: number, value: unknown): { rev: number } | Stored {
    const current = this.get(key)
    if (current.rev !== rev) return current
    return { rev: this.write(key, rev + 1, value) }
  }

  private write(key: string, rev: number, value: unknown): number {
    const text = JSON.stringify({ rev, value: value ?? null })
    if (new Blob([text]).size > MAX_BYTES) throw new DirectError(413, 'This is too large to save (limit 256 KB).')
    try {
      localStorage.setItem(PREFIX + key, text)
      this.fallback.delete(key)
    } catch (error) {
      if ((error as DOMException).name === 'QuotaExceededError')
        throw new DirectError(507, 'This browser has no room left to save. Download your data in Settings, then delete some drawings.')
      this.fallback.set(key, text)
    }
    this.tell(key, rev)
    return rev
  }

  private keys(): string[] {
    const found = new Set(this.fallback.keys())
    try {
      for (let i = 0; i < localStorage.length; i++) {
        const name = localStorage.key(i)
        if (name?.startsWith(PREFIX)) found.add(name.slice(PREFIX.length))
      }
    } catch {
      // Memory only.
    }
    return [...found].sort()
  }

  /** Every document by its key. */
  all(): Record<string, unknown> {
    return Object.fromEntries(this.keys().map((key) => [key, this.get(key).value]))
  }

  /** Makes the documents those of a copy. When one does not fit, all of them stay as they were. */
  replaceAll(state: Record<string, unknown>): void {
    // An empty document, because pages take a missing one for a server that lost it.
    const items = Object.entries({ ...Object.fromEntries(this.keys().map((key) => [key, {}])), ...state })
    const before = items.map(([key]) => [key, this.get(key)] as const)
    try {
      for (const [key, value] of items) this.write(key, this.get(key).rev + 1, value)
    } catch (error) {
      for (const [key, old] of before) if (old.rev > 0) this.write(key, this.get(key).rev + 1, old.value)
      throw error
    }
  }
}
