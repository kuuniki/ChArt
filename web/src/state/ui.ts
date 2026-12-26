import { MOST_RECENT } from '../lib/search'
import { computed, signal } from '@preact/signals'

const phoneQuery = matchMedia('(max-width: 760px), (max-height: 500px) and (pointer: coarse)')
export const isPhone = signal(phoneQuery.matches)
phoneQuery.addEventListener('change', (e) => {
  isPhone.value = e.matches
})

/** A phone on its side. */
const shortQuery = matchMedia('(max-height: 500px) and (pointer: coarse)')
export const shortScreen = signal(shortQuery.matches)
shortQuery.addEventListener('change', (e) => {
  shortScreen.value = e.matches
})

/** A phone layout with room for a chart's tools in its top row: a narrow window, a tablet, a phone on its side. */
const roomyQuery = matchMedia('(min-width: 600px)')
export const roomy = signal(roomyQuery.matches)
roomyQuery.addEventListener('change', (e) => {
  roomy.value = e.matches
})

/** The phone shows nothing but the chart. */
export const fullScreen = signal(false)

/** A short list kept on this device only, newest first. */
function remembered(key: string) {
  let saved: unknown
  try {
    saved = JSON.parse(localStorage.getItem(key) ?? '[]')
  } catch {
    saved = []
  }
  const list = signal<string[]>(Array.isArray(saved) ? saved.filter((x): x is string => typeof x === 'string').slice(0, MOST_RECENT) : [])
  const set = (next: string[]): void => {
    list.value = next
    try {
      localStorage.setItem(key, JSON.stringify(next))
    } catch {
      // Private browsing: remembered for this visit.
    }
  }
  return [list, set] as const
}
/** Symbols chosen from the search. */
export const [recentSymbols, setRecent] = remembered('wickit.recent')
/** Drawing tools picked up, to put the latest ones at hand. */
export const [recentTools, setRecentTools] = remembered('wickit.tools')

/** The phone's readings over the chart (the bar's prices and the indicators' names) stay shown. Kept on this device. */
const LEGEND = 'wickit.legend'
export const legendOpen = signal(
  (() => {
    try {
      return localStorage.getItem(LEGEND) === 'open'
    } catch {
      return false
    }
  })(),
)
export function setLegendOpen(open: boolean): void {
  legendOpen.value = open
  try {
    localStorage.setItem(LEGEND, open ? 'open' : 'closed')
  } catch {
    // Only a habit of this device.
  }
}

export type Screen = 'chart' | 'watchlist' | 'alerts' | 'layouts' | 'settings'
export const screen = signal<Screen>('chart')

export interface MenuItem {
  label: string
  run: () => void
  hint?: string
  selected?: boolean
  danger?: boolean
  disabled?: boolean
  /** Draws a line above this item. */
  split?: boolean
}

/** What a found symbol is for: the active chart, the watchlist, or a line over the chart. */
export type SearchMode = 'chart' | 'list' | 'compare'

export type Overlay =
  | { kind: 'search'; mode: SearchMode; text: string }
  | { kind: 'settings' }
  /** Passkeys, signed-in devices and people. `back` returns to Settings. */
  | { kind: 'account'; back: boolean }
  | { kind: 'indicators' }
  /** `back` returns to the list the person came from. */
  | { kind: 'indicator'; chart: string; id: string; back: boolean }
  /** What came of the trades of a strategy. */
  | { kind: 'results'; chart: string; id: string }
  /** Bring in an indicator from TradingView, by its link or its name. */
  | { kind: 'import'; text: string }
  /** The code of a script: a new one, or one to edit. */
  | { kind: 'code'; id: string | null }
  /** An alert to edit, or a new one that starts with these. */
  | { kind: 'alert'; id: string } | { kind: 'alert'; id: null; price?: number; line?: string; indicator?: string }
  /** Moves the active chart, or its replay, to a day. */
  | { kind: 'goto' }
  /** The command bar. */
  | { kind: 'commands' }
  | { kind: 'picture'; blob: Blob; name: string }
  | { kind: 'shortcuts' }
  | { kind: 'ask'; title: string; label: string; value: string; action: string; done: (text: string) => void }

export const overlay = signal<Overlay | null>(null)
/** `grid` lays a few short choices out side by side, which a thumb reaches faster than a long list. */
export const menu = signal<{ anchor: Anchor; items: MenuItem[]; label: string; grid: boolean } | null>(null)
export const gridAnchor = signal<HTMLElement | null>(null)
/** The menu of one chart: how it is drawn and what can be done with it. */
export const chartAnchor = signal<{ chart: string; anchor: Element } | null>(null)
export const covered = computed(
  () => overlay.value !== null || menu.value !== null || gridAnchor.value !== null || chartAnchor.value !== null,
)

/** The part of Settings to scroll to when it opens. */
export type SettingsPart = 'sources' | 'notifications' | 'scripts'
export const settingsPart = signal<SettingsPart | null>(null)

export function openSettings(part: SettingsPart | null = null): void {
  settingsPart.value = part
  if (isPhone.peek()) {
    overlay.value = null
    screen.value = 'settings'
  } else overlay.value = { kind: 'settings' }
}

export function openSearch(mode: SearchMode, text = ''): void {
  overlay.value = { kind: 'search', mode, text }
}

export function askName(title: string, action: string, value: string, done: (text: string) => void): void {
  overlay.value = { kind: 'ask', title, label: 'Name', value, action, done }
}

/** The place that a menu opens at: an element or a point. */
export type Anchor = Pick<Element, 'getBoundingClientRect'>
export const pointAnchor = (x: number, y: number): Anchor => ({ getBoundingClientRect: () => new DOMRect(x, y, 0, 0) })

export function openMenu(anchor: Anchor, label: string, items: MenuItem[], grid = false): void {
  menu.value = { anchor, items, label, grid }
}

/** Open dialogs, the topmost last. Nothing outside it can be seen or pressed, so messages have to be inside. */
export const modals = signal<readonly object[]>([])

export interface Toast {
  id: number
  text: string
  action?: { label: string; run: () => void }
}
export const toast = signal<Toast | null>(null)
let toastTimer = 0
let toastId = 0

export function showToast(text: string, action?: Toast['action']): void {
  window.clearTimeout(toastTimer)
  toast.value = { id: ++toastId, text, ...(action ? { action } : {}) }
  toastTimer = window.setTimeout(hideToast, action ? 8000 : 4000)
}

export function hideToast(): void {
  toast.value = null
}
