import { signal, type Signal } from '@preact/signals'
import { equal, merge3 } from '../lib/merge3'
import type { Stored } from '../lib/types'

export interface DocBackend {
  get(key: string): Promise<Stored>
  /** Rejects with `{status: 409, body: {rev, value}}` when `rev` is out of date. */
  put(key: string, rev: number, value: unknown, keepalive: boolean): Promise<{ rev: number }>
}

export interface DocCache {
  read(key: string): string | null
  write(key: string, text: string): void
}

export type SaveState = 'saved' | 'saving' | 'failed'

const SAVE_DELAY = 500
const RETRY_DELAY = 5000

/**
 * One JSON document kept on the server and edited on several devices. `base` is what the server
 * last held, which makes a three-way merge possible when two devices saved at the same time.
 */
export class SyncedDoc<T> {
  readonly value: Signal<T>
  readonly saving = signal<SaveState>('saved')
  rev = 0
  private base: T
  private busy = false
  private remoteRev = 0
  private timer: ReturnType<typeof setTimeout> | undefined
  private readonly key: string
  private readonly migrate: (raw: unknown) => T
  private readonly backend: DocBackend
  private readonly cache: DocCache

  constructor(key: string, migrate: (raw: unknown) => T, backend: DocBackend, cache: DocCache) {
    this.key = key
    this.migrate = migrate
    this.backend = backend
    this.cache = cache
    let value = migrate(null)
    this.base = value
    try {
      const saved = JSON.parse(cache.read(key) ?? 'null') as { rev: number; base: unknown; value: unknown } | null
      if (saved && typeof saved.rev === 'number') {
        this.rev = saved.rev
        this.base = migrate(saved.base)
        value = migrate(saved.value)
      }
    } catch {
      // A damaged cache is only a cache.
    }
    this.value = signal(value)
  }

  get dirty(): boolean {
    return !equal(this.value.value, this.base)
  }

  /** Fresh starting value for someone who has never saved anything. */
  seed(value: T): void {
    if (this.rev === 0 && !this.dirty) {
      this.base = value
      this.value.value = value
      this.persist()
    }
  }

  async pull(): Promise<void> {
    if (this.busy) return
    this.busy = true
    try {
      this.adopt(await this.backend.get(this.key))
    } finally {
      this.busy = false
    }
    this.afterWork()
  }

  update(change: (current: T) => T): void {
    const next = change(this.value.value)
    if (equal(next, this.value.value)) return
    this.value.value = next
    this.persist()
    this.schedule(SAVE_DELAY)
  }

  /** The server says someone saved revision `rev`. Our own saves echo back here too. */
  noticed(rev: number): void {
    this.remoteRev = Math.max(this.remoteRev, rev)
    if (!this.busy && this.remoteRev > this.rev) void this.pull().catch(() => {})
  }

  async flush(keepalive = false): Promise<void> {
    clearTimeout(this.timer)
    this.timer = undefined
    if (this.busy) return
    if (!this.dirty) {
      this.saving.value = 'saved'
      return
    }
    this.busy = true
    this.saving.value = 'saving'
    const sent = this.value.value
    let retry = false
    try {
      const { rev } = await this.backend.put(this.key, this.rev, sent, keepalive)
      this.rev = rev
      this.base = sent
      this.persist()
    } catch (error) {
      const { status, body } = error as { status?: number; body?: unknown }
      if (status === 409 && isStored(body)) this.adopt(body)
      else {
        retry = true
        this.saving.value = 'failed'
      }
    } finally {
      this.busy = false
    }
    if (retry) this.schedule(RETRY_DELAY)
    else this.afterWork()
  }

  private afterWork(): void {
    if (this.remoteRev > this.rev) void this.pull().catch(() => {})
    else if (this.dirty) this.schedule(SAVE_DELAY)
    else this.saving.value = 'saved'
  }

  private adopt(remote: Stored): void {
    if (remote.rev === this.rev && this.rev !== 0) return
    this.remoteRev = Math.max(this.remoteRev, remote.rev)
    if (remote.value === null || remote.value === undefined) {
      // The server lost its data. Treat what this device holds as unsaved.
      if (remote.rev === 0 && this.rev !== 0) {
        this.remoteRev = 0
        this.base = this.migrate(null)
      }
      this.rev = remote.rev
      this.persist()
      return
    }
    const theirs = this.migrate(remote.value)
    const merged = this.migrate(merge3(this.base, this.value.value, theirs))
    this.rev = remote.rev
    this.base = theirs
    if (!equal(merged, this.value.value)) this.value.value = merged
    this.persist()
  }

  private schedule(ms: number): void {
    clearTimeout(this.timer)
    this.saving.value = this.saving.value === 'failed' ? 'failed' : 'saving'
    this.timer = setTimeout(() => void this.flush(), ms)
  }

  private persist(): void {
    try {
      this.cache.write(this.key, JSON.stringify({ rev: this.rev, base: this.base, value: this.value.value }))
    } catch {
      // Private browsing can refuse storage; the server copy still counts.
    }
  }
}

function isStored(x: unknown): x is Stored {
  return typeof x === 'object' && x !== null && typeof (x as Stored).rev === 'number' && 'value' in x
}
