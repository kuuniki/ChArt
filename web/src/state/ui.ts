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

export type Screen = 'chart' | 'watchlist' | 'layouts' | 'settings'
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

export type Overlay =
  | { kind: 'search'; mode: 'chart' | 'list'; text: string }
  | { kind: 'settings' }
  | { kind: 'indicators' }
  /** `back` returns to the list the person came from. */
  | { kind: 'indicator'; chart: string; id: string; back: boolean }
  | { kind: 'ask'; title: string; label: string; value: string; action: string; done: (text: string) => void }

export const overlay = signal<Overlay | null>(null)
export const menu = signal<{ anchor: HTMLElement; items: MenuItem[]; label: string } | null>(null)
export const gridAnchor = signal<HTMLElement | null>(null)
export const covered = computed(() => overlay.value !== null || menu.value !== null || gridAnchor.value !== null)

/** The part of Settings to scroll to when it opens. */
export const settingsPart = signal<'sources' | null>(null)

export function openSettings(part: 'sources' | null = null): void {
  settingsPart.value = part
  if (isPhone.peek()) {
    overlay.value = null
    screen.value = 'settings'
  } else overlay.value = { kind: 'settings' }
}

export function openSearch(mode: 'chart' | 'list', text = ''): void {
  overlay.value = { kind: 'search', mode, text }
}

export function askName(title: string, action: string, value: string, done: (text: string) => void): void {
  overlay.value = { kind: 'ask', title, label: 'Name', value, action, done }
}

export function openMenu(anchor: HTMLElement, label: string, items: MenuItem[]): void {
  menu.value = { anchor, items, label }
}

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
