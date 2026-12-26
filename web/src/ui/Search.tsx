import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks'
import { api } from '../data/api'
import { infoOf, providerName, providerOf, providers, rememberSymbols } from '../data/market'
import { indicators } from '../indicators/engine'
import { DIRECT } from '../lib/direct'
import { symbolParts } from '../lib/format'
import { bumped, merged, pairsOf, type Pair } from '../lib/search'
import type { Hours, SymbolInfo } from '../lib/types'
import { activeChart, addRival, toggleInList, updateChart, watchlist } from '../state/app'
import { isPhone, openSettings, overlay, recentSymbols, screen, setRecent, showToast, type SearchMode } from '../state/ui'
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
  const pairs = pairsOf(result.items)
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
  }, [at, result.items])

  /** The market a pair stands for: one already listed, else the first that trades enough. */
  const primary = (p: Pair): string => (p.markets.find((m) => listed.includes(m.id)) ?? p.markets.find((m) => !m.busier) ?? p.markets[0]!).id

  const choose = (id: string) => {
    setRecent(bumped(recentSymbols.peek(), id))
    if (mode === 'list') {
      toggleInList(id)
      return
    }
    const chart = activeChart.peek().id
    if (mode === 'compare') addRival(chart, id, (kind) => indicators.peek()?.find(kind))
    else updateChart(chart, { symbol: id })
    if (isPhone.peek()) screen.value = 'chart'
    close()
  }

  const onKeyDown = (e: KeyboardEvent) => {
    const step = { ArrowDown: 1, ArrowUp: -1, PageDown: 8, PageUp: -8 }[e.key]
    if (step && pairs.length) {
      e.preventDefault()
      setAt(Math.max(0, Math.min(pairs.length - 1, at + step)))
    } else if (e.key === 'Enter' && pairs[at]) {
      e.preventDefault()
      choose(primary(pairs[at]))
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
          aria-activedescendant={pairs[at] ? `hit-${at}` : undefined}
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
        {!query && market === null && recentSymbols.value.length > 0 && <Recent choose={choose} listed={mode === 'list' ? listed : null} />}
        {pairs.map((p, i) => {
          const held = p.markets.filter((m) => listed.includes(m.id))
          const inList = held.length > 0
          const many = p.markets.length > 1
          const only = p.markets[0]!
          const label = p.quote ? `${p.base}/${p.quote}` : p.base
          return (
            <div class={`hit${many ? ' many' : ''}${i === at ? ' on' : ''}`} key={p.key} onPointerMove={() => i !== at && setAt(i)}>
              <button type="button" id={`hit-${i}`} role="option" aria-selected={i === at} tabIndex={-1} class="hit-main" onClick={() => choose(primary(p))}>
                <b>
                  {p.base}
                  {p.quote && <i>/{p.quote}</i>}
                </b>
                <span class="hit-name">{p.name}</span>
                {!many && (
                  <span class="badges">
                    {only.busier && (
                      <span class="scant" title={`Another ${p.base} market trades at least 20 times as much`}>
                        Few trades
                      </span>
                    )}
                    <span class="badge" data-provider={only.provider}>
                      {providerName(only.provider)}
                    </span>
                  </span>
                )}
              </button>
              <button
                type="button"
                class="square star"
                aria-pressed={inList}
                title={inList ? 'Remove from watchlist' : 'Add to watchlist'}
                aria-label={`${inList ? 'Remove' : 'Add'} ${label}${many ? '' : ` on ${providerName(only.provider)}`}`}
                onClick={() => (inList ? held.forEach((m) => toggleInList(m.id)) : toggleInList(primary(p)))}
              >
                <Icon name="star" size={18} />
              </button>
              {many && (
                <div class="venues" role="group" aria-label={`Markets for ${label}`}>
                  {p.markets.map((m) => (
                    <button
                      type="button"
                      class="venue"
                      key={m.id}
                      data-scant={!!m.busier}
                      title={m.busier ? 'Few trades on this market' : undefined}
                      aria-label={`${label} on ${providerName(m.provider)}`}
                      aria-pressed={mode === 'list' ? listed.includes(m.id) : undefined}
                      onClick={() => choose(m.id)}
                    >
                      {providerName(m.provider)}
                    </button>
                  ))}
                </div>
              )}
            </div>
          )
        })}
        {pairs.length === 0 && result.state === 'done' && (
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

/** What was chosen before, one tap away. */
function Recent({ choose, listed }: { choose: (id: string) => void; listed: readonly string[] | null }) {
  return (
    <div class="recent" role="group" aria-label="Recent">
      <h3>Recent</h3>
      <button
        type="button"
        class="text-button"
        onClick={() => {
          const kept = recentSymbols.peek()
          setRecent([])
          showToast('Cleared the recent searches', { label: 'Undo', run: () => setRecent(merged(recentSymbols.peek(), kept)) })
        }}
      >
        Clear
      </button>
      <div class="venues">
        {recentSymbols.value.map((id) => {
          const { base, quote } = symbolParts(id, infoOf(id).value ?? undefined)
          return (
            <button type="button" class="venue" key={id} aria-pressed={listed ? listed.includes(id) : undefined} onClick={() => choose(id)}>
              <b>{quote ? `${base}/${quote}` : base}</b>
              <small>{providerName(providerOf(id))}</small>
            </button>
          )
        })}
      </div>
    </div>
  )
}
