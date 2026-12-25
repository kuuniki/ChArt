import { useLayoutEffect, useRef } from 'preact/hooks'
import { CANDLES } from '../chart/colors'
import { loadProviders, providers, providersError } from '../data/market'
import { socket } from '../data/socket'
import { AboutPreview, YourData } from '../direct/Preview'
import { DIRECT } from '../lib/direct'
import { formatWhen } from '../lib/format'
import type { ProviderInfo } from '../lib/types'
import { COLOR_SETS } from '../lib/workspace'
import { me, prefs, saveState, setPrefs } from '../state/app'
import { Notifications } from '../alerts/Notifications'
import { fetching, setFetching } from '../state/scripts'
import { isPhone, overlay, settingsPart } from '../state/ui'
import { Glyph, Icon } from './Icon'
import { Backups } from './Backups'
import { Keys, useKeyForms } from './Keys'

const FEED: Record<ProviderInfo['status'], string> = {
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
  const { forms, error: keysError, reload } = useKeyForms()
  const sources = useRef<HTMLElement>(null)
  const ready = forms !== null
  const notifications = useRef<HTMLElement>(null)
  const imports = useRef<HTMLElement>(null)
  const part = settingsPart.value
  useLayoutEffect(() => {
    // The part before it has its full height only once the forms are there.
    if (!part || (part === 'sources' && !ready)) return
    settingsPart.value = null
    ;({ sources, notifications, scripts: imports })[part].current?.scrollIntoView()
  }, [ready, part])
  const offset = -new Date().getTimezoneOffset()
  const hours = `UTC${offset < 0 ? '\u2212' : '+'}${Math.floor(Math.abs(offset) / 60)}${offset % 60 ? `:${String(Math.abs(offset) % 60).padStart(2, '0')}` : ''}`
  return (
    <div class="settings">
      {DIRECT && <AboutPreview />}
      {!DIRECT && me.value && (
        <section class="group">
          <button
            type="button"
            class="account-row"
            onClick={() => {
              overlay.value = { kind: 'account', back: !isPhone.peek() }
            }}
          >
            <Icon name="identification-card" size={32} />
            <span>
              <b>{me.value.name}</b>
              <small>{me.value.owner ? 'Passkeys, signed-in devices and people' : 'Passkeys and signed-in devices'}</small>
            </span>
            <Glyph shape="chevron" />
          </button>
        </section>
      )}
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
        <p class="fine">Daily and weekly bars show the date of their market.</p>
      </section>
      {!DIRECT && (
        <section class="group" ref={notifications}>
          <h2>Alerts</h2>
          <Notifications />
        </section>
      )}
      <section class="group" ref={imports}>
        <h2>Indicators from TradingView</h2>
        <button type="button" class="switch-row" role="switch" aria-checked={fetching.value} onClick={() => void setFetching(!fetching.value)}>
          <span>
            Get scripts by link or name
            <small>Wickit asks tradingview.com only when you paste a link or search.</small>
          </span>
          <i class="switch" />
        </button>
      </section>
      <section class="group" ref={sources}>
        <h2>Data sources</h2>
        {socket.offline.value && <p class="alert">No live connection to Wickit. Reconnecting.</p>}
        {providersError.value && providers.value.length === 0 && (
          <p class="alert">
            {providersError.value}{' '}
            <button type="button" class="text-button" onClick={() => void loadProviders()}>
              Try again
            </button>
          </p>
        )}
        <ul class="sources">
          {providers.value.map((s) => {
            const form = forms?.find((f) => f.provider === s.id)
            const missing = s.keys === false
            return (
              <li key={s.id}>
                <span class="source-name">
                  <b>{s.name}</b>
                  <span class="feed" data-state={missing ? 'idle' : s.status}>
                    {missing ? (DIRECT ? 'On your NAS' : 'Needs keys') : (FEED[s.status] ?? s.status)}
                  </span>
                </span>
                {!missing && s.message && <p class="source-message">{s.message}</p>}
                {s.notes && (
                  <details class="source-notes">
                    <summary>
                      About this source
                      <Glyph shape="chevron" />
                    </summary>
                    <small>{s.notes}</small>
                  </details>
                )}
                {form && <Keys form={form} reload={reload} />}
              </li>
            )
          })}
        </ul>
        {keysError && (
          <p class="alert">
            {keysError}{' '}
            <button type="button" class="text-button" onClick={reload}>
              Try again
            </button>
          </p>
        )}
      </section>
      {DIRECT ? <YourData /> : <Backups />}
      {!isPhone.value && (
        <section class="group">
          <button type="button" class="account-row" onClick={() => (overlay.value = { kind: 'shortcuts' })}>
            <Icon name="keyboard" size={32} />
            <span>
              <b>Keyboard shortcuts</b>
              <small>Press ? on a chart to see them</small>
            </span>
            <Glyph shape="chevron" />
          </button>
        </section>
      )}
      <section class="group about">
        <h2>About</h2>
        <p>This version was built {formatWhen(__BUILT__, 'local')}.</p>
        <p>
          {saveState.value === 'failed'
            ? 'Your last changes are kept on this device and will be saved when the server answers.'
            : saveState.value === 'saving'
              ? 'Saving your changes.'
              : `Layouts and lists are saved ${DIRECT ? 'in this browser' : 'on your server'}.`}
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
