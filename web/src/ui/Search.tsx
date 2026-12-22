import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks'
import { api } from '../data/api'
import { providerName, rememberSymbols } from '../data/market'
import type { SymbolInfo } from '../lib/types'
import { activeChart, toggleInList, updateChart, watchlist } from '../state/app'
import { isPhone, overlay, screen } from '../state/ui'
import { Icon } from './Icon'
import { Modal } from './Modal'

type Result = { state: 'busy' | 'done'; items: SymbolInfo[] } | { state: 'failed'; message: string; items: SymbolInfo[] }

export function Search({ mode, text }: { mode: 'chart' | 'list'; text: string }) {
  const [query, setQuery] = useState(text)
  const [result, setResult] = useState<Result>({ state: 'busy', items: [] })
  const [at, setAt] = useState(0)
  const [attempt, setAttempt] = useState(0)
  const input = useRef<HTMLInputElement>(null)
  const listed = watchlist.value.symbols
  const items = result.items
  const close = () => {
    overlay.value = null
  }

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
          .symbols(query.trim(), 50, stop.signal)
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
  }, [query, attempt])

  useEffect(() => {
    document.getElementById(`hit-${at}`)?.scrollIntoView({ block: 'nearest' })
  }, [at, items])

  const choose = (info: SymbolInfo) => {
    if (mode === 'list') {
      toggleInList(info.id)
      return
    }
    updateChart(activeChart.peek().id, { symbol: info.id })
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
    <Modal class="sheet search" label={mode === 'list' ? 'Add symbols' : 'Change symbol'} close={close}>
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
          placeholder={mode === 'list' ? `Add to ${watchlist.value.name}` : 'Symbol or name'}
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
      <div class="hits" id="hits" role="listbox" aria-label="Symbols">
        {items.map((s, i) => {
          const inList = listed.includes(s.id)
          return (
            <div class={i === at ? 'hit on' : 'hit'} key={s.id} onPointerMove={() => i !== at && setAt(i)}>
              <button type="button" id={`hit-${i}`} role="option" aria-selected={i === at} tabIndex={-1} class="hit-main" onClick={() => choose(s)}>
                <b>
                  {s.base}
                  <i>/{s.quote}</i>
                </b>
                <span class="hit-name">{s.name}</span>
                <span class="badge" data-provider={s.provider}>
                  {providerName(s.provider)}
                </span>
              </button>
              <button
                type="button"
                class="square star"
                aria-pressed={inList}
                title={inList ? 'Remove from watchlist' : 'Add to watchlist'}
                aria-label={`${inList ? 'Remove' : 'Add'} ${s.base}/${s.quote} on ${providerName(s.provider)}`}
                onClick={() => toggleInList(s.id)}
              >
                <Icon name="star" size={18} />
              </button>
            </div>
          )
        })}
        {items.length === 0 && result.state === 'done' && (
          <p class="empty">
            {query.trim() ? `Nothing matches “${query.trim()}”. Try a ticker such as BTC or ETH.` : 'Type a ticker such as BTC.'}
          </p>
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
