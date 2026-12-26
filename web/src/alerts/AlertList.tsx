import { useEffect } from 'preact/hooks'
import { feedId, infoOf, plainId, quoteOf } from '../data/market'
import { DIRECT, NO_ALERTS } from '../lib/direct'
import { formatWhen } from '../lib/format'
import { isTimeframe } from '../lib/timeframe'
import { alertList, alertsState, clearFired, fired, loadAlerts, showChart, switchAlert, tickerOf } from '../state/alerts'
import { activeChart, prefs, wantQuotes } from '../state/app'
import { openSettings, overlay } from '../state/ui'
import { HidePanel } from '../ui/HidePanel'
import { Icon } from '../ui/Icon'
import { awayFrom, closeness, sentence } from './draft'
import { devices, pushState } from './push'
import type { AlertView } from './types'

/** The alerts of every symbol: a column on a computer, a page on a phone. */
export function AlertList() {
  const list = alertList.value
  const log = fired.value
  const silent = !DIRECT && alertsState.value === 'ready' && pushState.value !== null && pushState.value !== 'on' && devices.value.length === 0
  // Their prices are wanted while the list is on screen, to say how far off each alert is. Each is asked
  // for as the alert watches it: with trading outside hours or without.
  const priced = [...new Set(list.map((a) => a.symbol))].sort().join('\n')
  useEffect(() => wantQuotes(priced ? priced.split('\n') : []), [priced])
  return (
    <div class="watch">
      <header class="watch-head">
        <h1 class="list-title">Alerts</h1>
        {!DIRECT && (
          <button
            type="button"
            class="square"
            title="New alert (Alt+A)"
            aria-label="New alert"
            onClick={() => {
              overlay.value = { kind: 'alert', id: null }
            }}
          >
            <Icon name="plus" />
          </button>
        )}
        <HidePanel />
      </header>
      <div class="rows">
        {silent && (
          <button type="button" class="alert-silent" onClick={() => openSettings('notifications')}>
            <Icon name="bell" />
            <span>
              <b>No device gets notifications yet</b>
              <small>Set it up</small>
            </span>
          </button>
        )}
        {alertsState.value === 'failed' && (
          <div class="empty">
            <p>Your alerts could not be loaded. They keep running on the server.</p>
            <button type="button" class="button" onClick={() => void loadAlerts()}>
              Try again
            </button>
          </div>
        )}
        {DIRECT && (
          <div class="empty">
            <p>{NO_ALERTS}</p>
          </div>
        )}
        {!DIRECT && alertsState.value === 'ready' && list.length === 0 && (
          <div class="empty">
            <p>No alerts yet. They keep watch on the server, also when your devices are off.</p>
            <button
              type="button"
              class="button"
              onClick={() => {
                overlay.value = { kind: 'alert', id: null }
              }}
            >
              New alert for {tickerOf(activeChart.value.symbol)}
            </button>
          </div>
        )}
        <ul>
          {list.map((a) => (
            <Row key={a.id} alert={a} />
          ))}
        </ul>
        {log.length > 0 && (
          <section class="alert-log">
            <header>
              <h2>Went off</h2>
              <button type="button" class="text-button" onClick={() => void clearFired()}>
                Clear
              </button>
            </header>
            <ul>
              {log.map((f) => (
                <li key={f.id}>
                  <button type="button" class="row" title="Show the chart" onClick={() => showChart(f.series)}>
                    <span class="alert-text">
                      <b>
                        {f.title}
                        <time>{formatWhen(f.eventAt, prefs.value.zone)}</time>
                      </b>
                      <small>{f.body}</small>
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>
    </div>
  )
}

function Row({ alert }: { alert: AlertView }) {
  const on = alert.status === 'active'
  const ticker = tickerOf(alert.symbol)
  const chart = activeChart.value
  const here = feedId(chart.symbol, chart.ext) === alert.symbol && chart.tf === alert.tf
  const text = sentence(alert, infoOf(plainId(alert.symbol)).value?.tick)
  return (
    <li class="alert-row" data-on={on} data-here={here}>
      <button
        type="button"
        class="row"
        title="Edit"
        onClick={() => {
          overlay.value = { kind: 'alert', id: alert.id }
        }}
      >
        <span class="alert-text">
          <b>
            {ticker} <i>{isTimeframe(alert.tf) ? alert.tf : ''}</i>
          </b>
          <small>{text}</small>
          {alert.message && <small>“{alert.message}”</small>}
          {alert.problem && (
            <small class="alert-wait">
              <Icon name="warning" size={14} />
              {alert.problem}
            </small>
          )}
          {on && alert.expiresAt && <small>Until {formatWhen(alert.expiresAt, prefs.value.zone)}</small>}
          {!on && alert.lastFiredAt && <small>Went off {formatWhen(alert.lastFiredAt, prefs.value.zone)}</small>}
          {on && <Distance alert={alert} />}
        </span>
      </button>
      <button type="button" class="alert-switch" role="switch" aria-checked={on} aria-label={`${ticker}: ${text}`} title={on ? 'Turn off' : 'Turn on'} onClick={() => void switchAlert(alert.id, !on)}>
        <i class="switch" />
      </button>
    </li>
  )
}

/** For an alert on a price: how far the price still has to go. */
function Distance({ alert }: { alert: AlertView }) {
  const { left, right } = alert.condition
  const price = quoteOf(alert.symbol).value?.last
  if (left.type !== 'price' || right.type !== 'level' || !price) return null
  return (
    <span class="alert-distance">
      <span class="meter" aria-hidden="true">
        <i style={{ width: `${Math.max(3, closeness(right.value, price) * 100)}%` }} />
      </span>
      <small>{awayFrom(right.value, price)}</small>
    </span>
  )
}
