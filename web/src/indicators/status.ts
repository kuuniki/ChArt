import { signal } from '@preact/signals'
import type { Extras } from './types'

/** What an indicator on a chart has to say about itself, by the id of its settings. */
export interface Status {
  /** Why it stopped. */
  error: string | null
  notes: string[]
  looks: Extras['looks']
  score: Extras['score']
}

export const statuses = signal<Readonly<Record<string, Status>>>({})

export function report(id: string, found: (Omit<Status, 'score'> & Partial<Status>) | null): void {
  const now = found && { error: found.error, notes: found.notes, looks: found.looks, score: found.score ?? null }
  const before = statuses.peek()[id]
  if (!now || (!now.error && !now.notes.length && !now.looks.length && !now.score)) {
    if (!before) return
    const { [id]: _, ...rest } = statuses.peek()
    statuses.value = rest
  } else if (JSON.stringify(before) !== JSON.stringify(now)) statuses.value = { ...statuses.peek(), [id]: now }
}
