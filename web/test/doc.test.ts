import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { SyncedDoc, type DocBackend } from '../src/data/doc'
import type { Stored } from '../src/lib/types'

type Shape = { a: number; b: number }
const read = (raw: unknown): Shape => ({ a: 0, b: 0, ...(raw as Partial<Shape> | null) })

function server(start: Stored = { rev: 0, value: null }) {
  const box = { held: start, down: false, puts: 0 }
  const backend: DocBackend = {
    get: async () => box.held,
    put: async (_key, rev, value) => {
      box.puts++
      if (box.down) throw new Error('offline')
      if (rev !== box.held.rev) throw Object.assign(new Error('conflict'), { status: 409, body: box.held })
      box.held = { rev: rev + 1, value }
      return { rev: rev + 1 }
    },
  }
  return { box, backend }
}
function memory() {
  const map = new Map<string, string>()
  return { read: (k: string) => map.get(k) ?? null, write: (k: string, v: string) => void map.set(k, v) }
}

beforeEach(() => void vi.useFakeTimers())
afterEach(() => void vi.useRealTimers())

describe('synced document', () => {
  it('saves a burst of edits once', async () => {
    const { box, backend } = server()
    const doc = new SyncedDoc('k', read, backend, memory())
    for (let i = 1; i < 6; i++) doc.update((v) => ({ ...v, a: i }))
    await vi.advanceTimersByTimeAsync(600)
    expect(box).toMatchObject({ puts: 1, held: { rev: 1, value: { a: 5, b: 0 } } })
    expect(doc.saving.value).toBe('saved')
  })
  it('merges and saves again after a conflict', async () => {
    const { box, backend } = server({ rev: 3, value: { a: 1, b: 1 } })
    const doc = new SyncedDoc('k', read, backend, memory())
    await doc.pull()
    box.held = { rev: 4, value: { a: 1, b: 9 } }
    doc.update((v) => ({ ...v, a: 7 }))
    await vi.advanceTimersByTimeAsync(2000)
    expect(box.held).toEqual({ rev: 5, value: { a: 7, b: 9 } })
    expect(doc.value.value).toEqual({ a: 7, b: 9 })
  })
  it('adopts a save from another device and ignores its own echo', async () => {
    const { box, backend } = server({ rev: 1, value: { a: 1, b: 1 } })
    const get = vi.spyOn(backend, 'get')
    const doc = new SyncedDoc('k', read, backend, memory())
    await doc.pull()
    doc.noticed(1)
    expect(get).toHaveBeenCalledTimes(1)
    box.held = { rev: 2, value: { a: 2, b: 2 } }
    doc.noticed(2)
    await vi.advanceTimersByTimeAsync(0)
    expect(doc.value.value).toEqual({ a: 2, b: 2 })
  })
  it('keeps unsaved edits across a restart and sends them when the server is back', async () => {
    const { box, backend } = server({ rev: 1, value: { a: 1, b: 1 } })
    const cache = memory()
    const doc = new SyncedDoc('k', read, backend, cache)
    await doc.pull()
    box.down = true
    doc.update((v) => ({ ...v, a: 5 }))
    await vi.advanceTimersByTimeAsync(600)
    expect(doc.saving.value).toBe('failed')
    vi.clearAllTimers()

    const again = new SyncedDoc('k', read, backend, cache)
    expect(again.value.value.a).toBe(5)
    box.down = false
    box.held = { rev: 2, value: { a: 1, b: 8 } }
    await again.pull()
    await vi.advanceTimersByTimeAsync(600)
    expect(box.held).toEqual({ rev: 3, value: { a: 5, b: 8 } })
  })
  it('sends its copy again when the server lost its data', async () => {
    const { box, backend } = server({ rev: 4, value: { a: 3, b: 3 } })
    const doc = new SyncedDoc('k', read, backend, memory())
    await doc.pull()
    box.held = { rev: 0, value: null }
    await doc.pull()
    await vi.advanceTimersByTimeAsync(600)
    expect(box.held).toEqual({ rev: 1, value: { a: 3, b: 3 } })
  })
  it('does not save a first-visit seed until something is edited', async () => {
    const { box, backend } = server()
    const doc = new SyncedDoc('k', read, backend, memory())
    await doc.pull()
    doc.seed({ a: 4, b: 4 })
    await vi.advanceTimersByTimeAsync(2000)
    expect([box.puts, doc.value.value.a]).toEqual([0, 4])
  })
})
