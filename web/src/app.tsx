import { computed, effect } from '@preact/signals'
import { useEffect } from 'preact/hooks'
import { CANDLES } from './chart/colors'
import { ChartPane } from './chart/ChartPane'
import { socket } from './data/socket'
import {
  activeChart,
  boot,
  device,
  layout,
  layouts,
  maximised,
  prefs,
  saveState,
  selectLayout,
  shownCharts,
  start,
  toggleDraw,
  toggleLink,
  toggleRail,
  trackQuotes,
} from './state/app'
import { IndicatorPicker } from './indicators/Picker'
import { IndicatorSettings } from './indicators/SettingsSheet'
import { activeLayer } from './state/drawings'
import { covered, gridAnchor, hideToast, isPhone, openSearch, openSettings, overlay, screen, toast, type Screen } from './state/ui'
import { DrawBar } from './draw/ui/DrawBar'
import { Ask } from './ui/Ask'
import { GridThumb } from './ui/GridPicker'
import type { IconName } from './ui/icon-names'
import { Glyph, Icon, Mark } from './ui/Icon'
import { layoutMenu, LayoutsScreen, LINKS, newLayoutPrompt } from './ui/Layouts'
import { MenuHost } from './ui/Menu'
import { Modal } from './ui/Modal'
import { Search } from './ui/Search'
import { SettingsBody } from './ui/Settings'
import { Watchlist } from './ui/Watchlist'

const listVisible = computed(() => (isPhone.value ? screen.value === 'watchlist' : device.value.rail))

effect(() => {
  const c = CANDLES[prefs.value.colors]
  document.documentElement.style.setProperty('--up', c.up)
  document.documentElement.style.setProperty('--down', c.down)
})

function onKey(e: KeyboardEvent): void {
  if (covered.peek() || e.defaultPrevented) return
  if (activeLayer.peek()?.key(e)) return e.preventDefault()
  if (e.ctrlKey || e.metaKey || e.altKey) return
  if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return
  // The browser closes an open panel on Escape, and nothing behind it.
  if (document.querySelector(':popover-open')) return
  if (e.key === 'Escape' && maximised.peek()) maximised.value = null
  else if (e.key === '/') {
    e.preventDefault()
    overlay.value = { kind: 'indicators' }
  } else if (/^[a-z]$/i.test(e.key)) {
    e.preventDefault()
    openSearch('chart', e.key.toUpperCase())
  }
}

export function App() {
  useEffect(() => {
    void start()
    const stop = trackQuotes(listVisible)
    addEventListener('keydown', onKey)
    return () => {
      stop()
      removeEventListener('keydown', onKey)
    }
  }, [])

  const b = boot.value
  if (b.phase === 'loading') {
    return (
      <div class="splash" aria-label="Loading Wickit">
        <Mark size={48} />
      </div>
    )
  }
  if (b.phase === 'blocked') {
    return (
      <div class="splash" role="alert">
        <Mark size={48} />
        <h1>Wickit can’t open</h1>
        <p>{b.message}</p>
        <button type="button" class="button" onClick={() => void start()}>
          Try again
        </button>
      </div>
    )
  }
  return (
    <>
      {isPhone.value ? <Phone /> : <Desktop />}
      <Overlays />
    </>
  )
}

function Overlays() {
  const o = overlay.value
  const t = toast.value
  const close = () => {
    overlay.value = null
  }
  return (
    <>
      {o?.kind === 'search' && <Search mode={o.mode} text={o.text} />}
      {o?.kind === 'ask' && <Ask ask={o} />}
      {o?.kind === 'indicators' && <IndicatorPicker />}
      {o?.kind === 'indicator' && <IndicatorSettings key={o.id} chart={o.chart} id={o.id} back={o.back} />}
      {o?.kind === 'settings' && (
        <Modal class="sheet settings-sheet" label="Settings" close={close}>
          <header class="sheet-head">
            <h2>Settings</h2>
            <button type="button" class="square" aria-label="Close" title="Close" onClick={close}>
              <Icon name="multiply" />
            </button>
          </header>
          <SettingsBody />
        </Modal>
      )}
      <MenuHost />
      <div class="toast-area" aria-live="polite">
        {t && (
          <div class="toast" key={t.id}>
            <span>{t.text}</span>
            {t.action && (
              <button
                type="button"
                onClick={() => {
                  t.action!.run()
                  hideToast()
                }}
              >
                {t.action.label}
              </button>
            )}
          </div>
        )}
      </div>
    </>
  )
}

function Status() {
  if (socket.offline.value) {
    return (
      <span class="status bad" role="status">
        <Icon name="warning" size={16} />
        No live data. Reconnecting
      </span>
    )
  }
  if (saveState.value === 'failed') return <span class="status">Changes not saved yet</span>
  return null
}

function Grid() {
  const l = layout.value
  const full = maximised.value
  return (
    <main class="grid" data-grid={full ? '1' : l.grid} key={l.id}>
      {shownCharts.value.map((c, i) => (
        <ChartPane key={c.id} config={c} slot={i} hidden={full !== null && full !== c.id} />
      ))}
    </main>
  )
}

function Desktop() {
  const l = layout.value
  return (
    <div class="desktop" data-rail={device.value.rail} data-draw={device.value.draw} data-solo={l.grid === '1' || maximised.value !== null}>
      <header class="topbar">
        <button
          type="button"
          class="square"
          aria-pressed={device.value.rail}
          title={device.value.rail ? 'Hide the watchlist' : 'Show the watchlist'}
          aria-label="Watchlist"
          onClick={toggleRail}
        >
          <Glyph shape="rail" />
        </button>
        <span class="brand">
          <Mark size={22} />
          Wickit
        </span>
        <nav class="tabs" aria-label="Layouts">
          {layouts.value.map((x) => {
            const on = x.id === l.id
            return (
              <button
                type="button"
                key={x.id}
                class={on ? 'tab on' : 'tab'}
                aria-current={on}
                title={on ? 'Rename, duplicate or delete' : `Open ${x.name}`}
                onClick={(e) => (on ? layoutMenu(e.currentTarget, x) : selectLayout(x.id))}
                onContextMenu={(e) => {
                  e.preventDefault()
                  layoutMenu(e.currentTarget, x)
                }}
              >
                <span>{x.name}</span>
                {on && <Glyph shape="chevron" />}
              </button>
            )
          })}
          <button type="button" class="square" title="New layout" aria-label="New layout" onClick={newLayoutPrompt}>
            <Icon name="plus" size={18} />
          </button>
        </nav>
        <Status />
        <button
          type="button"
          class="draw-toggle"
          aria-pressed={device.value.draw}
          title={device.value.draw ? 'Hide the drawing tools' : 'Show the drawing tools'}
          onClick={toggleDraw}
        >
          <Icon name="pencil" />
          Draw
        </button>
        <button
          type="button"
          class="grid-button"
          title="Charts on screen"
          onClick={(e) => {
            gridAnchor.value = e.currentTarget
          }}
        >
          <GridThumb grid={l.grid} />
          <Glyph shape="chevron" />
        </button>
        <div class="links" role="group" aria-label="Link charts">
          <Icon name="link" />
          {LINKS.map((k) => (
            <button type="button" key={k.key} class="chip" aria-pressed={l.link[k.key]} title={k.hint} onClick={() => toggleLink(k.key)}>
              {k.name}
            </button>
          ))}
        </div>
        <button
          type="button"
          class="square"
          title="Settings"
          aria-label="Settings"
          onClick={() => openSettings()}
        >
          <Icon name="gear" />
        </button>
      </header>
      {device.value.rail && (
        <aside class="rail" aria-label="Watchlist">
          <Watchlist />
        </aside>
      )}
      {device.value.draw && activeLayer.value && <DrawBar layer={activeLayer.value} />}
      <Grid />
    </div>
  )
}

const NAV: { id: Screen; name: string; icon: IconName }[] = [
  { id: 'chart', name: 'Chart', icon: 'chart-increasing' },
  { id: 'watchlist', name: 'Watchlist', icon: 'star' },
  { id: 'layouts', name: 'Layouts', icon: 'bookmark-tabs' },
  { id: 'settings', name: 'Settings', icon: 'gear' },
]

function Phone() {
  const at = screen.value
  const chart = activeChart.value
  return (
    <div class="phone">
      <div class="phone-status">
        <Status />
      </div>
      <div class="phone-chart" hidden={at !== 'chart'}>
        <ChartPane key={`${layout.value.id}/${chart.id}`} config={chart} slot={0} hidden={false} />
      </div>
      {at === 'watchlist' && <Watchlist />}
      {at === 'layouts' && <LayoutsScreen />}
      {at === 'settings' && (
        <div class="page">
          <header class="page-head">
            <h1>Settings</h1>
          </header>
          <SettingsBody />
        </div>
      )}
      <nav class="bottom-nav" aria-label="Main">
        {NAV.map((n) => (
          <button
            type="button"
            key={n.id}
            aria-current={at === n.id ? 'page' : undefined}
            onClick={() => {
              screen.value = n.id
            }}
          >
            <Icon name={n.icon} size={24} />
            {n.name}
          </button>
        ))}
      </nav>
    </div>
  )
}
