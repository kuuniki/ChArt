import type { ComponentChildren } from 'preact'
import { useLayoutEffect, useState } from 'preact/hooks'
import { CANDLES } from '../chart/colors'
import { loadProviders, providers, providersError } from '../data/market'
import { socket } from '../data/socket'
import { AboutPreview, YourData } from '../direct/Preview'
import { DIRECT } from '../lib/direct'
import { formatWhen } from '../lib/format'
import { changeServer, inIphoneApp } from '../lib/shell'
import type { ProviderInfo } from '../lib/types'
import { COLOR_SETS } from '../lib/workspace'
import { device, me, prefs, saveState, setPrefs } from '../state/app'
import { Notifications } from '../alerts/Notifications'
import { pushState } from '../alerts/push'
import { fetching, setFetching } from '../state/scripts'
import { isPhone, overlay, settingsPart, type SettingsPart } from '../state/ui'
import { Glyph, Icon } from './Icon'
import type { IconName } from './icon-names'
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

type Section = 'look' | 'alerts' | 'tradingview' | 'sources' | 'backups' | 'about'

const SECTION_OF: Record<SettingsPart, Section> = { sources: 'sources', notifications: 'alerts', scripts: 'tradingview' }

/** One line of the menu: what it is about, and how things stand there. */
function Item({ icon, name, now, open }: { icon: IconName; name: string; now: ComponentChildren; open: () => void }) {
  return (
    <button type="button" class="account-row" onClick={open}>
      <Icon name={icon} size={28} />
      <span>
        <b>{name}</b>
        <small>{now}</small>
      </span>
      <Glyph shape="chevron" />
    </button>
  )
}

/** A short menu, and behind each line the settings it names. */
export function SettingsBody() {
  const p = prefs.value
  const { forms, error: keysError, reload } = useKeyForms()
  const [section, setSection] = useState<Section | null>(null)
  const part = settingsPart.value
  useLayoutEffect(() => {
    if (!part) return
    settingsPart.value = null
    setSection(SECTION_OF[part])
  }, [part])
  const offset = -new Date().getTimezoneOffset()
  const hours = `UTC${offset < 0 ? '\u2212' : '+'}${Math.floor(Math.abs(offset) / 60)}${offset % 60 ? `:${String(Math.abs(offset) % 60).padStart(2, '0')}` : ''}`
  const needKeys = providers.value.filter((s) => s.keys === false).length
  const live = providers.value.filter((s) => s.status === 'live').length
  const notify = pushState.value === 'on' ? 'Notifications on' : pushState.value === 'blocked' ? 'Notifications blocked' : pushState.value === 'app' ? 'No notifications in the app' : 'Notifications off'
  const app = inIphoneApp()
  if (section === null)
    return (
      <div class="settings menu-list">
        {DIRECT && <AboutPreview />}
        {!DIRECT && me.value && (
          <Item
            icon="identification-card"
            name={me.value.name}
            now={me.value.owner ? 'Passkeys, signed-in devices and people' : 'Passkeys and signed-in devices'}
            open={() => {
              overlay.value = { kind: 'account', back: !isPhone.peek() }
            }}
          />
        )}
        <Item icon="artist-palette" name="Look" now={`${CANDLES[p.colors].name} · ${p.zone === 'utc' ? 'UTC' : 'this device’s time'}`} open={() => setSection('look')} />
        {!DIRECT && <Item icon="bell" name="Alerts" now={`${notify} · sound ${device.value.sound ? 'on' : 'off'}`} open={() => setSection('alerts')} />}
        <Item icon="puzzle-piece" name="TradingView indicators" now={fetching.value ? 'On' : 'Off'} open={() => setSection('tradingview')} />
        <Item icon="satellite-antenna" name="Data sources" now={`${live} live${needKeys ? ` · ${needKeys} ${DIRECT ? 'on your NAS' : 'need keys'}` : ''}`} open={() => setSection('sources')} />
        <Item
          icon="floppy-disk"
          name={DIRECT ? 'Your data' : 'Backups'}
          now={DIRECT ? 'Download and restore' : 'Every day, on your server'}
          open={() => setSection('backups')}
        />
        {!isPhone.value && <Item icon="keyboard" name="Keyboard shortcuts" now="Press ? on a chart to see them" open={() => (overlay.value = { kind: 'shortcuts' })} />}
        {app && <Item icon="globe-with-meridians" name="Server address" now={location.host} open={changeServer} />}
        <Item icon="information" name="About" now="Version and licences" open={() => setSection('about')} />
      </div>
    )
  return (
    <div class="settings">
      <button type="button" class="settings-back" onClick={() => setSection(null)}>
        <Glyph shape="chevron" />
        Settings
      </button>
      {section === 'look' && (
        <>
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
        </>
      )}
      {section === 'alerts' && !DIRECT && (
        <section class="group">
          <h2>Alerts</h2>
          <Notifications />
        </section>
      )}
      {section === 'tradingview' && (
        <>
          <section class="group">
            <h2>Indicators from TradingView</h2>
            <button type="button" class="switch-row" role="switch" aria-checked={fetching.value} onClick={() => void setFetching(!fetching.value)}>
              <span>
                Get scripts by link or name
                <small>Wickit asks tradingview.com only when you paste a link or search.</small>
              </span>
              <i class="switch" />
            </button>
          </section>
        </>
      )}
      {section === 'sources' && (
        <>
          <section class="group">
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
        </>
      )}
      {section === 'backups' && (DIRECT ? <YourData /> : <Backups />)}
      {section === 'about' && (
        <>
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
        </>
      )}
    </div>
  )
}
