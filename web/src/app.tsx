import { computed, effect } from '@preact/signals'
import { useEffect } from 'preact/hooks'
import { CANDLES } from './chart/colors'
import { ChartMenuHost } from './chart/ChartMenu'
import { ChartPane } from './chart/ChartPane'
import { GoTo } from './chart/GoTo'
import { PictureSheet } from './chart/PictureSheet'
import { ReplayBar } from './chart/ReplayBar'
import { socket } from './data/socket'
import { NoAlerts } from './direct/Preview'
import { DIRECT } from './lib/direct'
import { gridCount } from './lib/workspace'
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
  showSide,
  start,
  toggleDraw,
  toggleLink,
  toggleSide,
  trackQuotes,
} from './state/app'
import { CodeSheet } from './indicators/CodeSheet'
import { ImportSheet } from './indicators/Import'
import { IndicatorPicker } from './indicators/Picker'
import { ResultsSheet } from './indicators/ResultsSheet'
import { IndicatorSettings } from './indicators/SettingsSheet'
import { startAlerts } from './state/alerts'
import { activeLayer } from './state/drawings'
import { startScripts } from './state/scripts'
import { fullScreen, gridAnchor, isPhone, legendOpen, openSettings, modals, overlay, screen, type Screen } from './state/ui'
import { DrawBar } from './draw/ui/DrawBar'
import { Ask } from './ui/Ask'
import { GridThumb } from './ui/GridPicker'
import { Toasts } from './ui/Toasts'
import type { IconName } from './ui/icon-names'
import { Glyph, Icon, Mark } from './ui/Icon'
import { layoutMenu, LayoutsScreen, LINKS, newLayoutPrompt } from './ui/Layouts'
import { MenuHost } from './ui/Menu'
import { Modal } from './ui/Modal'
import { Search } from './ui/Search'
import { SettingsBody } from './ui/Settings'
import { onKey, ShortcutSheet, TypedTimeframe } from './ui/shortcuts'
import { Watchlist } from './ui/Watchlist'
import { AccountSheet } from './account/AccountSheet'
import { SignIn } from './account/SignIn'
import { ChangeServer } from './ui/ChangeServer'
import { AlertList } from './alerts/AlertList'
import { AlertSheet } from './alerts/AlertSheet'
import { Commands } from './ui/Commands'

/** How the key held for a shortcut is written on this computer. */
const MODIFIER = /Mac|iP/.test(navigator.platform) ? '\u2318' : 'Ctrl'

const listVisible = computed(() =>
  isPhone.value ? screen.value === 'watchlist' : device.value.rail && device.value.side === 'watchlist',
)

effect(() => {
  const c = CANDLES[prefs.value.colors]
  document.documentElement.style.setProperty('--up', c.up)
  document.documentElement.style.setProperty('--down', c.down)
})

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
  const ready = b.phase === 'ready'
  useEffect(() => {
    if (!ready) return
    startAlerts()
    startScripts()
  }, [ready])
  if (b.phase === 'loading') {
    return (
      <div class="splash" aria-label="Loading Wickit">
        <Mark size={48} />
      </div>
    )
  }
  if (b.phase === 'signin') return <SignIn stranger={b.stranger} problem={b.problem} />
  if (b.phase === 'blocked') {
    return (
      <div class="splash" role="alert">
        <Mark size={48} />
        <h1>Wickit can’t open</h1>
        <p>{b.message}</p>
        <button type="button" class="button" onClick={() => void start()}>
          Try again
        </button>
        <ChangeServer />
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
  const close = () => {
    overlay.value = null
  }
  return (
    <>
      {o?.kind === 'search' && <Search mode={o.mode} text={o.text} />}
      {o?.kind === 'ask' && <Ask ask={o} />}
      {o?.kind === 'indicators' && <IndicatorPicker />}
      {o?.kind === 'indicator' && <IndicatorSettings key={o.id} chart={o.chart} id={o.id} back={o.back} />}
      {o?.kind === 'results' && <ResultsSheet key={o.id} chart={o.chart} id={o.id} />}
      {o?.kind === 'import' && <ImportSheet text={o.text} />}
      {o?.kind === 'code' && <CodeSheet key={o.id ?? 'new'} id={o.id} />}
      {o?.kind === 'alert' && DIRECT && <NoAlerts />}
      {o?.kind === 'alert' && !DIRECT && (
        <AlertSheet key={o.id ?? 'new'} id={o.id} {...(o.id === null ? { price: o.price, line: o.line, indicator: o.indicator } : {})} />
      )}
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
      {o?.kind === 'goto' && <GoTo />}
      {o?.kind === 'commands' && <Commands />}
      {o?.kind === 'picture' && <PictureSheet blob={o.blob} name={o.name} />}
      {o?.kind === 'shortcuts' && <ShortcutSheet />}
      {o?.kind === 'account' && <AccountSheet back={o.back} />}
      <TypedTimeframe />
      <MenuHost />
      <ChartMenuHost />
      {modals.value.length === 0 && <Toasts />}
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
          aria-pressed={device.value.rail && device.value.side === 'watchlist'}
          title={device.value.rail && device.value.side === 'watchlist' ? 'Hide the watchlist' : 'Show the watchlist'}
          aria-label="Watchlist"
          onClick={() => toggleSide('watchlist')}
        >
          <Icon name="star" />
        </button>
        <button
          type="button"
          class="square"
          aria-pressed={device.value.rail && device.value.side === 'alerts'}
          title={device.value.rail && device.value.side === 'alerts' ? 'Hide the alerts' : 'Show the alerts'}
          aria-label="Alerts"
          onClick={() => toggleSide('alerts')}
        >
          <Icon name="bell" />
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
        <button type="button" class="tool commands-button" title="Open a symbol, set an alert, change the layout and more" aria-label="Commands" onClick={() => (overlay.value = { kind: 'commands' })}>
          <Icon name="magnifying-glass-tilted-left" />
          <kbd>{MODIFIER} K</kbd>
        </button>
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
          {gridCount(l.grid) === 1 ? '1 chart' : `${gridCount(l.grid)} charts`}
          <Glyph shape="chevron" />
        </button>
        {/* One chart has nothing to link with. */}
        {gridCount(l.grid) > 1 && (
          <div class="links" role="group" aria-label="Link charts">
            <Icon name="link" />
            {LINKS.map((k) => (
              <button type="button" key={k.key} class="chip" aria-pressed={l.link[k.key]} title={k.hint} onClick={() => toggleLink(k.key)}>
                {k.name}
              </button>
            ))}
          </div>
        )}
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
      {device.value.rail ? (
        <aside class="rail" aria-label={device.value.side === 'alerts' ? 'Alerts' : 'Watchlist'}>
          {device.value.side === 'alerts' ? <AlertList /> : <Watchlist />}
        </aside>
      ) : (
        // A strip stays at the edge, so it is plain how the panel comes back.
        <button
          type="button"
          class="rail-open"
          title={`Show the ${device.value.side}, or press [`}
          aria-label={`Show the ${device.value.side}`}
          onClick={() => showSide(device.peek().side)}
        >
          <Glyph shape="chevron" />
        </button>
      )}
      {device.value.draw && activeLayer.value && <DrawBar layer={activeLayer.value} />}
      <Grid />
      <ReplayBar />
    </div>
  )
}

const NAV: { id: Screen; name: string; icon: IconName }[] = [
  { id: 'chart', name: 'Chart', icon: 'chart-increasing' },
  { id: 'watchlist', name: 'Watchlist', icon: 'star' },
  { id: 'alerts', name: 'Alerts', icon: 'bell' },
  { id: 'layouts', name: 'Layouts', icon: 'bookmark-tabs' },
  { id: 'settings', name: 'Settings', icon: 'gear' },
]

function Phone() {
  const at = screen.value
  const chart = activeChart.value
  // Full screen is for the chart alone; anywhere else brings the rest back.
  const full = fullScreen.value && at === 'chart'
  useEffect(() => {
    if (!full) return
    const leave = (e: KeyboardEvent) => e.key === 'Escape' && (fullScreen.value = false)
    addEventListener('keydown', leave)
    return () => removeEventListener('keydown', leave)
  }, [full])
  return (
    <div class={full ? 'phone full' : 'phone'} data-legend={legendOpen.value ? 'open' : 'closed'}>
      <div class="phone-status">
        <Status />
      </div>
      <div class="phone-chart" hidden={at !== 'chart'}>
        <ChartPane key={`${layout.value.id}/${chart.id}`} config={chart} slot={0} hidden={false} />
      </div>
      {at === 'watchlist' && <Watchlist />}
      {at === 'alerts' && <AlertList />}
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
