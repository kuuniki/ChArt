import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks'
import { api } from '../data/api'
import { providerName, providers, rememberSymbols } from '../data/market'
import { indicators } from '../indicators/engine'
import { DIRECT } from '../lib/direct'
import { symbolParts } from '../lib/format'
import type { Hours, SymbolInfo } from '../lib/types'
import { activeChart, addRival, toggleInList, updateChart, watchlist } from '../state/app'
import { isPhone, openSettings, overlay, screen, type SearchMode } from '../state/ui'
import { Icon } from './Icon'
import { Modal } from './Modal'

const keysNote = (word: string): string => (DIRECT ? `They need Wickit on your NAS and your own free ${word}.` : `It is free, but needs your own ${word}.`)
const MARKETS: { id: Hours | null; name: string; needs: string }[] = [
  { id: null, name: 'All', needs: '' },
  { id: 'always', name: 'Crypto', needs: '' },
  { id: 'us_stocks', name: 'Stocks', needs: `US stocks and ETFs come from Alpaca. ${keysNote('keys')}` },
  { id: 'forex', name: 'Forex, gold, oil', needs: `Forex, gold and oil come from OANDA. ${keysNote('key')}` },
]

type Result = { state: 'busy' | 'done'; items: SymbolInfo[] } | { state: 'failed'; message: string; items: SymbolInfo[] }

export function Search({ mode, text }: { mode: SearchMode; text: string }) {
  const [query, setQuery] = useState(text)
  const [result, setResult] = useState<Result>({ state: 'busy', items: [] })
  const [at, setAt] = useState(0)
  const [market, setMarket] = useState<Hours | null>(null)
  const [attempt, setAttempt] = useState(0)
  const input = useRef<HTMLInputElement>(null)
  const listed = watchlist.value.symbols
  const items = result.items
  const close = () => {
    overlay.value = null
  }
  const without = (hours: Hours | null) => {
    const all = providers.value.filter((p) => hours === null || p.hours === hours)
    return all.length > 0 && all.every((p) => p.keys === false)
  }
  const needs = MARKETS.find((m) => m.id === market && without(m.id))?.needs
  const someMissing = market === null && MARKETS.some((m) => m.id && without(m.id))

  useLayoutEffect(() => {
    const el = input.current
    el?.focus()
    el?.setSelectionRange(el.value.length, el.value.length)
  }, [])

  useEffect(() => {
    const stop = new AbortController()
    const t = setTimeout(
      () => {
        api
          .symbols(query.trim(), 50, market, stop.signal)
          .then((found) => {
            rememberSymbols(found)
            setResult({ state: 'done', items: found })
            setAt(0)
          })
          .catch((error: unknown) => {
            if (stop.signal.aborted) return
            const message = error instanceof Error ? error.message : 'Search failed.'
            setResult({ state: 'failed', message, items: [] })
          })
      },
      query ? 120 : 0,
    )
    return () => {
      clearTimeout(t)
      stop.abort()
    }
  }, [query, market, attempt])

  useEffect(() => {
    document.getElementById(`hit-${at}`)?.scrollIntoView({ block: 'nearest' })
  }, [at, items])

  const choose = (info: SymbolInfo) => {
    if (mode === 'list') {
      toggleInList(info.id)
      return
    }
    const chart = activeChart.peek().id
    if (mode === 'compare') addRival(chart, info.id, (kind) => indicators.peek()?.find(kind))
    else updateChart(chart, { symbol: info.id })
    if (isPhone.peek()) screen.value = 'chart'
    close()
  }

  const onKeyDown = (e: KeyboardEvent) => {
    const step = { ArrowDown: 1, ArrowUp: -1, PageDown: 8, PageUp: -8 }[e.key]
    if (step && items.length) {
      e.preventDefault()
      setAt(Math.max(0, Math.min(items.length - 1, at + step)))
    } else if (e.key === 'Enter' && items[at]) {
      e.preventDefault()
      choose(items[at])
    }
  }

  return (
    <Modal class="sheet search" label={{ chart: 'Change symbol', list: 'Add symbols', compare: 'Compare with' }[mode]} close={close}>
      <div class="search-box">
        <Icon name="magnifying-glass-tilted-left" />
        <input
          ref={input}
          type="text"
          inputMode="search"
          enterkeyhint="go"
          autocomplete="off"
          autocapitalize="characters"
          autocorrect="off"
          spellcheck={false}
          placeholder={{ chart: 'Symbol or name', list: `Add to ${watchlist.value.name}`, compare: 'Compare with' }[mode]}
          aria-label="Symbol or name"
          role="combobox"
          aria-expanded="true"
          aria-controls="hits"
          aria-activedescendant={items[at] ? `hit-${at}` : undefined}
          value={query}
          onInput={(e) => setQuery(e.currentTarget.value)}
          onKeyDown={onKeyDown}
        />
        <button type="button" class="text-button" onClick={close}>
          {mode === 'list' ? 'Done' : 'Cancel'}
        </button>
      </div>
      <div class="markets" role="radiogroup" aria-label="Market">
        {MARKETS.map((m) => (
          <button
            type="button"
            role="radio"
            key={m.name}
            aria-checked={m.id === market}
            class={m.id === market ? 'chip on' : 'chip'}
            onClick={() => {
              setMarket(m.id)
              input.current?.focus()
            }}
          >
            {m.name}
          </button>
        ))}
      </div>
      <div class="hits" id="hits" role="listbox" aria-label="Symbols">
        {items.map((s, i) => {
          const inList = listed.includes(s.id)
          const parts = symbolParts(s.id, s)
          return (
            <div class={i === at ? 'hit on' : 'hit'} key={s.id} onPointerMove={() => i !== at && setAt(i)}>
              <button type="button" id={`hit-${i}`} role="option" aria-selected={i === at} tabIndex={-1} class="hit-main" onClick={() => choose(s)}>
                <b>
                  {parts.base}
                  {parts.quote && <i>/{parts.quote}</i>}
                </b>
                <span class="hit-name">{s.name}</span>
                <span class="badges">
                  {s.busier && (
                    <span class="scant" title={`Another ${parts.base} market trades at least 20 times as much`}>
                      Few trades
                    </span>
                  )}
                  <span class="badge" data-provider={s.provider}>
                    {providerName(s.provider)}
                  </span>
                </span>
              </button>
              <button
                type="button"
                class="square star"
                aria-pressed={inList}
                title={inList ? 'Remove from watchlist' : 'Add to watchlist'}
                aria-label={`${inList ? 'Remove' : 'Add'} ${parts.quote ? `${parts.base}/${parts.quote}` : parts.base} on ${providerName(s.provider)}`}
                onClick={() => toggleInList(s.id)}
              >
                <Icon name="star" size={18} />
              </button>
            </div>
          )
        })}
        {items.length === 0 && result.state === 'done' && (
          <div class="empty">
            <p>{needs ?? (query.trim() ? `Nothing matches “${query.trim()}”.` : 'Type a ticker or a name.')}</p>
            {!needs && query.trim() && someMissing && <p>Stocks and forex can be found once {DIRECT ? 'Wickit runs on your NAS' : 'their free keys are added'}.</p>}
            {!DIRECT && (needs || (query.trim() && someMissing)) && (
              <button type="button" class="button" onClick={() => openSettings('sources')}>
                Add keys in Settings
              </button>
            )}
          </div>
        )}
        {result.state === 'failed' && (
          <div class="empty" role="alert">
            <p>{result.message}</p>
            <button type="button" class="button" onClick={() => setAttempt(attempt + 1)}>
              Try again
            </button>
          </div>
        )}
      </div>
    </Modal>
  )
}
