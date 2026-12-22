import { CANDLES } from '../chart/colors'
import { loadProviders, providers, providersError } from '../data/market'
import { socket } from '../data/socket'
import type { FeedState } from '../lib/types'
import { COLOR_SETS } from '../lib/workspace'
import { account, prefs, saveState, setPrefs } from '../state/app'

const FEED: Record<FeedState, string> = {
  live: 'Live',
  connecting: 'Connecting',
  down: 'Offline',
  idle: 'Not in use',
}

function CandleSample({ up, down }: { up: string; down: string }) {
  const bars: [number, number, number, number, boolean][] = [
    [6, 14, 30, 38, false],
    [18, 20, 34, 40, true],
    [30, 10, 24, 30, true],
    [42, 6, 12, 26, false],
    [54, 4, 14, 22, true],
  ]
  return (
    <svg class="sample" viewBox="0 0 62 44" width="62" height="44" aria-hidden="true">
      {bars.map(([x, top, bottom, low, rising]) => (
        <g key={x} fill={rising ? up : down}>
          <rect x={x} y={top - 3} width="1" height={low - top + 3} />
          <rect x={x - 3} y={top} width="7" height={bottom - top} />
        </g>
      ))}
    </svg>
  )
}

export function SettingsBody() {
  const p = prefs.value
  const offset = -new Date().getTimezoneOffset()
  const hours = `UTC${offset < 0 ? '\u2212' : '+'}${Math.floor(Math.abs(offset) / 60)}${offset % 60 ? `:${String(Math.abs(offset) % 60).padStart(2, '0')}` : ''}`
  return (
    <div class="settings">
      <section class="group">
        <h2>Candle colours</h2>
        <div class="color-sets" role="radiogroup" aria-label="Candle colours">
          {COLOR_SETS.map((id) => (
            <button type="button" key={id} role="radio" aria-checked={p.colors === id} class={p.colors === id ? 'on' : ''} onClick={() => setPrefs({ colors: id })}>
              <CandleSample up={CANDLES[id].up} down={CANDLES[id].down} />
              <span>
                <b>{CANDLES[id].name}</b>
                <small>{CANDLES[id].hint}</small>
              </span>
            </button>
          ))}
        </div>
      </section>
      <section class="group">
        <h2>Time on the chart axis</h2>
        <div class="segments" role="radiogroup" aria-label="Time zone">
          <button type="button" role="radio" aria-checked={p.zone === 'local'} onClick={() => setPrefs({ zone: 'local' })}>
            This device ({hours})
          </button>
          <button type="button" role="radio" aria-checked={p.zone === 'utc'} onClick={() => setPrefs({ zone: 'utc' })}>
            UTC
          </button>
        </div>
        <p class="fine">Daily and weekly bars always use UTC dates.</p>
      </section>
      <section class="group">
        <h2>Data sources</h2>
        {socket.offline.value && <p class="alert">No live connection to Wickline. Reconnecting.</p>}
        {providersError.value && providers.value.length === 0 && (
          <p class="alert">
            {providersError.value}{' '}
            <button type="button" class="text-button" onClick={() => void loadProviders()}>
              Try again
            </button>
          </p>
        )}
        <ul class="sources">
          {providers.value.map((s) => (
            <li key={s.id}>
              <span class="source-name">
                <b>{s.name}</b>
                <span class="feed" data-state={s.status}>
                  {FEED[s.status] ?? s.status}
                </span>
              </span>
              {s.notes.length > 0 && <small>{Array.isArray(s.notes) ? s.notes.join(' ') : s.notes}</small>}
            </li>
          ))}
        </ul>
      </section>
      <section class="group about">
        <h2>About</h2>
        <p>
          {account.value && <>Signed in as {account.value}. </>}
          {saveState.value === 'failed'
            ? 'Your last changes are kept on this device and will be saved when the server answers.'
            : saveState.value === 'saving'
              ? 'Saving your changes.'
              : 'Layouts and lists are saved on your server.'}
        </p>
        <p>
          Charts are drawn with{' '}
          <a href="https://www.tradingview.com/" target="_blank" rel="noopener noreferrer">
            TradingView
          </a>{' '}
          Lightweight Charts™ (Apache 2.0), copyright 2025 TradingView, Inc. Icons: Microsoft Fluent Emoji (MIT). Typeface:
          Atkinson Hyperlegible Next (OFL).
        </p>
      </section>
    </div>
  )
}
