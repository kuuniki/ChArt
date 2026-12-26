import { DirectError } from './errors'
import type { Kept, Shelf } from './scripts'
import { isKey, type StateStore } from './state'

/** The form of the file. */
const FORM = 1

/**
 * Everything that someone made here, in the form of the server's backups (`crates/server/src/backups.rs`),
 * so that a Wickit with a server can take it over.
 */
export interface Copy {
  wickit: number
  name: string
  made: number
  state: Record<string, unknown>
  alerts: unknown[]
  scripts: Kept[]
}

export async function makeCopy(state: StateStore, shelf: Shelf): Promise<Copy> {
  return { wickit: FORM, name: '', made: Math.floor(Date.now() / 1000), state: state.all(), alerts: [], scripts: await shelf.kept() }
}

const isText = (value: unknown): value is string => typeof value === 'string'
const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)

function isScript(s: unknown): s is Kept {
  if (!isObject(s) || !isText(s['id']) || !s['id'].startsWith('script:') || typeof s['made'] !== 'number') return false
  const texts = ['name', 'short', 'author', 'link', 'licence', 'origin', 'version', 'source']
  return texts.every((key) => isText(s[key])) && isObject(s['libraries']) && Object.values(s['libraries']).every(isText)
}

/** Reads a file, also one that someone picked by mistake. */
export function readCopy(text: string): Copy {
  const wrong = () => new DirectError(400, 'This is not a file with the data of a Wickit account.')
  let copy: unknown
  try {
    copy = JSON.parse(text)
  } catch {
    throw wrong()
  }
  if (!isObject(copy) || typeof copy['wickit'] !== 'number' || !isObject(copy['state'])) throw wrong()
  if (copy['wickit'] > FORM) throw new DirectError(400, 'This file is from a newer Wickit. Update this one first.')
  const { scripts = [], alerts = [] } = copy
  if (!Array.isArray(scripts) || !Array.isArray(alerts)) throw wrong()
  if (!scripts.every(isScript)) throw new DirectError(400, 'This file has scripts that Wickit cannot keep.')
  const state = Object.fromEntries(Object.entries(copy['state']).filter(([key, value]) => isKey(key) && value !== null))
  return { wickit: FORM, name: '', made: Number(copy['made']) || 0, state, alerts, scripts }
}

/** Makes everything as it was in the copy. Answers with what could not be put back. */
export async function putBack(copy: Copy, state: StateStore, shelf: Shelf): Promise<string[]> {
  state.replaceAll(copy.state)
  await shelf.replaceAll(copy.scripts)
  return copy.alerts.length > 0 ? ['Everything but the alerts is back. They need Wickit on your NAS.'] : []
}
