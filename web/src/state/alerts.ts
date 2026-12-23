import { batch, computed, signal } from '@preact/signals'
import { api } from '../data/api'
import { infoOf, plainId } from '../data/market'
import { socket } from '../data/socket'
import { checkPush, devices, loadDevices, pushState } from '../alerts/push'
import { chime } from '../alerts/sound'
import type { Alert, AlertView, Firing } from '../alerts/types'
import { symbolParts } from '../lib/format'
import { isTimeframe } from '../lib/timeframe'
import { newId } from '../lib/workspace'
import { activeChart, device, selectChart, shownCharts, showSide, updateChart } from './app'
import { isPhone, openSettings, overlay, screen, showToast } from './ui'

export const alerts = signal<AlertView[]>([])
export const fired = signal<Firing[]>([])
export const alertsState = signal<'loading' | 'ready' | 'failed'>('loading')

/** Those that are on first, each group with the newest on top: ids begin with the time. */
export const alertList = computed(() => {
  const all = [...alerts.value].sort((a, b) => (a.id < b.id ? 1 : -1))
  return [...all.filter((a) => a.status === 'active'), ...all.filter((a) => a.status !== 'active')]
})

const reason = (error: unknown): string => (error instanceof Error ? error.message : 'Wickit did not answer.')

let asked = 0
export async function loadAlerts(): Promise<void> {
  const mine = ++asked
  try {
    const { alerts: list, log } = await api.alerts()
    if (mine !== asked) return
    batch(() => {
      alerts.value = list
      fired.value = log
      alertsState.value = 'ready'
    })
  } catch {
    // A list that is already on screen stays.
    if (mine === asked && alertsState.peek() !== 'ready') alertsState.value = 'failed'
  }
}

/** Saves an alert and switches it on. Returns what went wrong. */
export async function saveAlert(alert: Alert): Promise<string | null> {
  const before = alerts.peek().find((a) => a.id === alert.id)
  try {
    await api.saveAlert(alert)
    if (before && before.status !== 'active') await api.switchAlert(alert.id, true)
  } catch (error) {
    return reason(error)
  }
  await loadAlerts()
  return null
}

export async function switchAlert(id: string, on: boolean): Promise<void> {
  const before = alerts.peek()
  const alert = before.find((a) => a.id === id)
  const over = on && !!alert?.expiresAt && alert.expiresAt <= Date.now() / 1000
  alerts.value = before.map((a) => (a.id === id ? { ...a, status: on ? 'active' : 'paused', ...(over ? { expiresAt: null } : {}) } : a))
  try {
    if (alert && over) {
      await api.saveAlert({ ...settings(alert), expiresAt: null })
      showToast('Turned on without an end date, because the old one had passed.')
    }
    await api.switchAlert(id, on)
  } catch (error) {
    alerts.value = before
    showToast(reason(error))
  }
}

const settings = ({ status: _s, firedCount: _c, lastFiredAt: _l, problem: _p, ...alert }: AlertView): Alert => alert

export async function removeAlert(id: string): Promise<void> {
  const before = alerts.peek()
  const gone = before.find((a) => a.id === id)
  if (!gone) return
  alerts.value = before.filter((a) => a.id !== id)
  try {
    await api.removeAlert(id)
  } catch (error) {
    alerts.value = before
    showToast(reason(error))
    return
  }
  showToast('Alert deleted', {
    label: 'Undo',
    run: () => {
      void (async () => {
        const again = { ...settings(gone), id: newId() }
        const problem = await saveAlert(again)
        if (problem) showToast(problem)
        else if (gone.status !== 'active') await switchAlert(again.id, false)
      })()
    },
  })
}

/** The line moves at once; if the server refuses, it jumps back. */
export async function moveAlert(id: string, value: number): Promise<void> {
  const before = alerts.peek()
  const view = before.find((a) => a.id === id)
  if (view?.condition.right.type !== 'level') return
  const old = view.condition.right.value
  const moved: AlertView = { ...view, condition: { ...view.condition, right: { type: 'level', value } } }
  alerts.value = before.map((a) => (a.id === id ? moved : a))
  try {
    await api.saveAlert(settings(moved))
    showToast('Alert moved', { label: 'Undo', run: () => void moveAlert(id, old) })
  } catch (error) {
    alerts.value = before
    showToast(reason(error))
  }
}

export async function clearFired(): Promise<void> {
  try {
    await api.clearFired()
    fired.value = []
  } catch (error) {
    showToast(reason(error))
  }
}

/** Opens a chart for something in the list or in a notification. */
export function showChart(series: { symbol: string; tf: string }): void {
  const symbol = plainId(series.symbol)
  const tf = isTimeframe(series.tf) ? series.tf : activeChart.peek().tf
  const charts = shownCharts.peek()
  const found = charts.find((c) => c.symbol === symbol && c.tf === tf) ?? charts.find((c) => c.symbol === symbol)
  const chart = found ?? activeChart.peek()
  const before = { symbol: chart.symbol, tf: chart.tf }
  batch(() => {
    overlay.value = null
    screen.value = 'chart'
    selectChart(chart.id)
    if (before.symbol !== symbol || before.tf !== tf) updateChart(chart.id, { symbol, tf })
  })
  if (before.symbol !== symbol) showToast(`Now showing ${tickerOf(symbol)}`, { label: 'Undo', run: () => updateChart(chart.id, before) })
}

export function showAlerts(): void {
  overlay.value = null
  if (isPhone.peek()) screen.value = 'alerts'
  else showSide('alerts')
}

/** Follows the address inside a notification. */
export function followLink(url: URL): void {
  const symbol = url.searchParams.get('symbol')
  if (symbol) showChart({ symbol, tf: url.searchParams.get('tf') ?? '' })
  else if (url.searchParams.has('alerts')) showAlerts()
  else if (url.searchParams.get('settings') === 'account') overlay.value = { kind: 'account', back: false }
}

export function tickerOf(symbol: string): string {
  const plain = plainId(symbol)
  const { base, quote } = symbolParts(plain, infoOf(plain).value ?? undefined)
  return quote ? `${base}/${quote}` : base
}

/** After the first alert is made, someone whose phone stays silent should know why. */
export function nudge(): void {
  if (pushState.peek() === 'on' || devices.peek().length > 0) showToast('Alert set')
  else showToast('Alert set. No device gets notifications yet.', { label: 'Set up', run: () => openSettings('notifications') })
}

let started = false
export function startAlerts(): void {
  if (started) return
  started = true
  socket.onMessage((msg) => {
    if (msg.type === 'alerts') {
      void loadAlerts()
      void loadDevices().catch(() => {})
    } else if (msg.type === 'fired') {
      const { firing } = msg
      showToast(`${firing.title}: ${firing.body}`, { label: 'Show', run: () => showChart(firing.series) })
      // A notification makes its own sound.
      if (device.peek().sound && !(document.hidden && pushState.peek() === 'on')) chime()
    }
  })
  socket.onOpen(() => void loadAlerts())
  void loadAlerts()
  void loadDevices().catch(() => {})
  void checkPush().catch(() => {})
  if ('serviceWorker' in navigator) {
    navigator.serviceWorker.addEventListener('message', (e: MessageEvent<{ type?: string; url?: string } | null>) => {
      if (e.data?.type === 'wickit-open' && e.data.url) followLink(new URL(e.data.url, location.origin))
    })
    // Messages sent while the page was loading are held back until this.
    navigator.serviceWorker.startMessages()
  }
  if (location.search) {
    followLink(new URL(location.href))
    history.replaceState(null, '', location.pathname)
  }
}

