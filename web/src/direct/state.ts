import type { Stored } from '../lib/types'
import { DirectError } from './errors'

/** This origin may host other pages, so everything carries a prefix. */
const PREFIX = 'wickline.direct.state.'
const MAX_BYTES = 256 * 1024
const FORMAT = 'wickline-state'

type Notice = (key: string, rev: number) => void

export interface SavedFile {
  format: typeof FORMAT
  version: 1
  savedAt: string
  state: Record<string, unknown>
}

const isKey = (key: string): boolean => /^[A-Za-z0-9][\w:./-]{0,120}$/.test(key)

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
        throw new DirectError(507, 'This browser has no room left to save. Export a copy, then delete some drawings.')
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

  exportAll(): SavedFile {
    const state: Record<string, unknown> = {}
    for (const key of this.keys()) state[key] = this.get(key).value
    return { format: FORMAT, version: 1, savedAt: new Date().toISOString(), state }
  }

  /**
   * Replaces every item the file contains and leaves the others alone. All of it is checked before anything
   * is written. Returns the replaced keys.
   */
  importAll(text: string): string[] {
    let file: Partial<SavedFile> | null
    try {
      file = JSON.parse(text) as Partial<SavedFile> | null
    } catch {
      throw new DirectError(400, 'This file is not a Wickline export.')
    }
    const state = file?.state
    if (file?.format !== FORMAT || typeof state !== 'object' || state === null || Array.isArray(state))
      throw new DirectError(400, 'This file is not a Wickline export.')
    if (file.version !== 1) throw new DirectError(400, 'This file comes from a newer version of Wickline.')
    const items = Object.entries(state)
    for (const [key, value] of items) {
      if (!isKey(key)) throw new DirectError(400, 'This file has an item with an invalid name.')
      if (new Blob([JSON.stringify(value)]).size > MAX_BYTES - 64)
        throw new DirectError(413, `The item "${key}" in this file is too large.`)
    }
    const before = items.map(([key]) => [key, this.get(key)] as const)
    try {
      for (const [key, value] of items) this.write(key, this.get(key).rev + 1, value)
    } catch (error) {
      for (const [key, old] of before) if (old.rev > 0) this.write(key, this.get(key).rev + 1, old.value)
      throw error
    }
    return items.map(([key]) => key)
  }
}
