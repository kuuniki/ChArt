import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks'
import { takePicture } from '../chart/actions'
import { api } from '../data/api'
import { providerName, rememberSymbols } from '../data/market'
import { indicators, loadIndicators } from '../indicators/engine'
import { asked, marketIn, matches, sought, together } from '../lib/commands'
import { DIRECT } from '../lib/direct'
import { symbolParts } from '../lib/format'
import { bumped, pairsOf, type Pair } from '../lib/search'
import { TIMEFRAMES, tfName } from '../lib/timeframe'
import type { SymbolInfo } from '../lib/types'
import { GRIDS, gridName } from '../lib/workspace'
import { activeChart, addIndicator, addRival, device, layout, layouts, removeFromList, selectLayout, setGrid, toggleInList, toggleSide, updateChart, watchlist } from '../state/app'
import { pickReplay } from '../state/replay'
import { isPhone, openSettings, overlay, recentSymbols, setRecent, showToast } from '../state/ui'
import { Icon } from './Icon'
import type { IconName } from './icon-names'
import { Modal } from './Modal'

interface Action {
  key: string
  icon: IconName
  label: string
  hint?: string
  run: () => void
}

/** Things to do without a symbol. `words` is what else typing them finds; `quiet` ones wait to be asked for. */
type Command = Action & { words: string; quiet?: boolean }

/** Things to do with a market. `verbs` is how a sentence asks for them; `said` ones only answer a sentence. */
type MarketAction = Action & { verbs: string; said?: boolean }

const close = () => {
  overlay.value = null
}

function commands(query: string): Command[] {
  const chart = activeChart.value
  const current = layout.value
  const lib = indicators.value
  const list: Command[] = []
  if (!DIRECT) list.push({ key: 'alert', icon: 'bell', label: 'New alert', words: 'price', run: () => (overlay.value = { kind: 'alert', id: null }) })
  list.push({ key: 'indicators', icon: 'bar-chart', label: 'Add indicator…', words: 'study', run: () => (overlay.value = { kind: 'indicators' }) })
  if (query) {
    for (const m of lib?.list ?? [])
      list.push({ key: `ind-${m.id}`, icon: 'bar-chart', label: `Add ${m.name}`, hint: 'indicator', words: `${m.short} indicator`, run: () => addIndicator(chart.id, m, (kind) => lib!.find(kind)) })
    for (const t of TIMEFRAMES)
      if (t !== chart.tf) list.push({ key: `tf-${t}`, icon: 'spiral-calendar', label: `Change timeframe to ${tfName(t)}`, hint: t, words: `${t} bars`, run: () => updateChart(chart.id, { tf: t }) })
  }
  // With nothing typed, one change of layout stands for them all.
  const offered = current.grid === '1' ? '4' : '1'
  for (const g of GRIDS)
    if (g !== current.grid) list.push({ key: `grid-${g}`, icon: 'card-index-dividers', label: `Change to ${gridName(g)}`, hint: 'layout', words: 'grid split', quiet: g !== offered, run: () => setGrid(g) })
  for (const l of layouts.value)
    if (l.id !== current.id) list.push({ key: `layout-${l.id}`, icon: 'card-index-dividers', label: `Open layout ${l.name}`, words: 'switch', quiet: true, run: () => selectLayout(l.id) })
  const { rail, side } = device.value
  if (!isPhone.peek())
    list.push({ key: 'panel', icon: side === 'alerts' ? 'bell' : 'star', label: `${rail ? 'Hide' : 'Show'} the ${side}`, words: 'side panel sidebar collapse open close', quiet: true, run: () => toggleSide(side) })
  list.push(
    { key: 'goto', icon: 'spiral-calendar', label: 'Go to a date', words: 'jump history', run: () => (overlay.value = { kind: 'goto' }) },
    { key: 'replay', icon: 'fast-forward-button', label: 'Replay bars', words: 'bar replay practice', run: () => pickReplay() },
    { key: 'picture', icon: 'camera', label: 'Take a picture of the chart', words: 'screenshot save share', run: () => void takePicture() },
    { key: 'settings', icon: 'gear', label: 'Settings', words: 'open preferences colours backups sources', run: () => openSettings() },
    { key: 'keys', icon: 'keyboard', label: 'Keyboard shortcuts', words: 'keys help', run: () => (overlay.value = { kind: 'shortcuts' }) },
  )
  if (!query) return list.filter((c) => !c.quiet)
  // "4 ch" is four charts before it is a change to four hours.
  const first = (c: Command) => Number(together(c.label, query))
  return list
    .filter((c) => matches(`${c.label} ${c.words}`, query))
    .sort((a, b) => first(b) - first(a))
    .slice(0, 8)
}

const labelOf = (p: Pair): string => (p.quote ? `${p.base}/${p.quote}` : p.base)

/** What can be done with one market: open it, set it beside the chart's own, watch it. */
function marketActions(pair: Pair): MarketAction[] {
  const listed = watchlist.value
  const held = pair.markets.find((m) => listed.symbols.includes(m.id))
  const market = held ?? pair.markets.find((m) => !m.busier) ?? pair.markets[0]!
  const id = market.id
  const chart = activeChart.value
  const name = labelOf(pair)
  const open = () => {
    setRecent(bumped(recentSymbols.peek(), id))
    updateChart(chart.id, { symbol: id })
  }
  const list: MarketAction[] = [{ key: `open-${id}`, icon: 'chart-increasing', label: `Open ${name}`, verbs: 'open', hint: providerName(market.provider), run: open }]
  if (chart.symbol !== id && !chart.compare.some((r) => r.symbol === id))
    list.push({ key: `compare-${id}`, icon: 'balance-scale', label: `Compare with ${name}`, verbs: 'compare with', hint: 'on this chart', run: () => addRival(chart.id, id, (kind) => indicators.peek()?.find(kind)) })
  if (!DIRECT)
    list.push({
      key: `alert-${id}`,
      icon: 'bell',
      label: `New alert on ${name}`,
      verbs: 'new alert on',
      run: () => {
        // The alert is set on the chart's symbol, so the chart turns to it first.
        open()
        overlay.value = { kind: 'alert', id: null }
      },
    })
  list.push({
    key: `watch-${id}`,
    icon: 'star',
    label: held ? `Remove ${name} from ${listed.name}` : `Add ${name} to ${listed.name}`,
    verbs: held ? 'remove from' : 'add to watch',
    run: () => {
      // Removing says so itself, and offers to undo it.
      if (held) return removeFromList(id)
      toggleInList(id)
      showToast(`Added ${name} to ${listed.name}`)
    },
  })
  // Asked to watch what is watched already, say so: Enter must not add the next pair instead.
  if (held) list.push({ key: `held-${id}`, icon: 'star', label: `${name} is already on ${listed.name}`, verbs: 'add to watch', said: true, run: () => {} })
  return list
}

/** Ctrl K: one line to open a symbol, set an alert, change the layout and the rest. */
export function Commands() {
  const [query, setQuery] = useState('')
  const [found, setFound] = useState<SymbolInfo[]>([])
  const [at, setAt] = useState(0)
  const input = useRef<HTMLInputElement>(null)
  const typed = query.trim()
  const ticker = marketIn(typed)

  useLayoutEffect(() => input.current?.focus(), [])
  useEffect(() => void loadIndicators(), [])
  useEffect(() => {
    setAt(0)
    if (!ticker) return setFound([])
    const stop = new AbortController()
    const timer = setTimeout(() => {
      api
        .symbols(ticker, 20, null, stop.signal)
        .then((items) => {
          rememberSymbols(items)
          setFound(items)
          setAt(0)
        })
        .catch(() => {
          if (!stop.signal.aborted) setFound([])
        })
    }, 120)
    return () => {
      clearTimeout(timer)
      stop.abort()
    }
  }, [ticker])

  // What the last search found stays on screen only while it still answers to what is typed.
  const pairs = pairsOf(found.filter((s) => sought({ ...symbolParts(s.id, s), name: s.name }, ticker))).slice(0, 3)
  const [best, ...others] = pairs
  // "alert on eth" asks for that one thing, of each pair found. A name alone gets all there is for
  // the best pair, and opening the others.
  const markets: Action[] =
    ticker !== typed
      ? pairs.flatMap(marketActions).filter((a) => asked(a.verbs, typed))
      : best
        ? [...marketActions(best).filter((a) => !a.said), ...others.map((p) => marketActions(p)[0]!)]
        : []
  const general = commands(typed)
  // A ticker being typed puts its market first; a word such as "alert" puts the commands first.
  const byTicker = best && best.base.toLowerCase().startsWith(ticker.toLowerCase().split('/')[0]!)
  const actions: Action[] = byTicker ? [...markets, ...general] : [...general, ...markets]
  const on = Math.min(at, actions.length - 1)

  useEffect(() => {
    document.getElementById(`command-${on}`)?.scrollIntoView({ block: 'nearest' })
  }, [on])

  const run = (action: Action) => {
    close()
    action.run()
  }

  return (
    <Modal class="sheet search commands" label="Commands" close={close}>
      <div class="search-box">
        <Icon name="magnifying-glass-tilted-left" />
        <input
          ref={input}
          type="text"
          autocomplete="off"
          autocorrect="off"
          spellcheck={false}
          placeholder="Symbol or command"
          aria-label="Symbol or command"
          role="combobox"
          aria-expanded="true"
          aria-controls="commands"
          aria-activedescendant={actions[on] ? `command-${on}` : undefined}
          value={query}
          onInput={(e) => setQuery(e.currentTarget.value)}
          onKeyDown={(e) => {
            const step = { ArrowDown: 1, ArrowUp: -1 }[e.key]
            if (step && actions.length) {
              e.preventDefault()
              setAt((on + step + actions.length) % actions.length)
            } else if (e.key === 'Enter' && actions[on]) {
              e.preventDefault()
              run(actions[on])
            }
          }}
        />
        <button type="button" class="text-button" onClick={close}>
          Cancel
        </button>
      </div>
      <div class="hits" id="commands" role="listbox" aria-label="Commands">
        {actions.map((a, i) => (
          <button
            type="button"
            id={`command-${i}`}
            key={a.key}
            role="option"
            aria-selected={i === on}
            tabIndex={-1}
            class="command"
            onPointerMove={() => i !== on && setAt(i)}
            onClick={() => run(a)}
          >
            <Icon name={a.icon} size={18} />
            <span>{a.label}</span>
            {a.hint && <small>{a.hint}</small>}
          </button>
        ))}
        {actions.length === 0 && (
          <div class="empty">
            <p>Nothing matches “{typed}”.</p>
          </div>
        )}
      </div>
    </Modal>
  )
}
