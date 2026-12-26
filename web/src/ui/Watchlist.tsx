import { useComputed, useSignal } from '@preact/signals'
import { useRef } from 'preact/hooks'
import { Change } from '../chart/ChartPane'
import { countsTicks, infoOf, providerName, providerOf, quoteOf } from '../data/market'
import { daySignal, longSignal } from '../data/recent'
import { VOLUME } from '../indicators/Rows'
import { formatPercent, formatPrice, formatVolume, guessTick, symbolParts } from '../lib/format'
import { pickSort, rangeAt, sorted, sparkPath, type SortBy } from '../lib/watch'
import { move } from '../lib/workspace'
import {
  activeChart,
  addList,
  deleteList,
  device,
  lists,
  removeFromList,
  renameList,
  selectList,
  setListSymbols,
  setSort,
  updateChart,
  watchlist,
} from '../state/app'
import { askName, isPhone, openMenu, openSearch, screen } from '../state/ui'
import { HidePanel } from './HidePanel'
import { Glyph, Icon } from './Icon'

function openLists(anchor: HTMLElement): void {
  const current = watchlist.peek()
  openMenu(anchor, 'Watchlists', [
    ...lists.peek().map((l) => ({
      label: l.name,
      hint: String(l.symbols.length),
      selected: l.id === current.id,
      run: () => selectList(l.id),
    })),
    { label: 'New list', split: true, run: () => askName('New watchlist', 'Create list', '', addList) },
    {
      label: `Rename “${current.name}”`,
      run: () => askName('Rename watchlist', 'Rename', current.name, (name) => renameList(current.id, name)),
    },
    {
      label: `Delete “${current.name}”`,
      danger: true,
      disabled: lists.peek().length < 2,
      run: () => deleteList(current.id),
    },
  ])
}

export function Watchlist() {
  const list = watchlist.value
  const editing = useSignal(false)
  const drag = useSignal<{ from: number; to: number; dy: number } | null>(null)
  const rows = useRef<HTMLUListElement>(null)
  const edit = editing.value && list.symbols.length > 0
  // The rows are drawn again only when their order changes, not with every price.
  const order = useComputed(() =>
    sorted(watchlist.value.symbols, device.value.sort, label, (s) => changeOf(s)).join('\n'),
  )
  // Editing is of the list's own order.
  const shown = edit || !list.symbols.length ? list.symbols : order.value.split('\n')
  const sort = device.value.sort

  const startDrag = (e: PointerEvent, from: number): void => {
    const handle = e.currentTarget as HTMLElement
    const height = rows.current!.children[from]!.getBoundingClientRect().height
    const y0 = e.clientY + rows.current!.scrollTop
    handle.setPointerCapture(e.pointerId)
    drag.value = { from, to: from, dy: 0 }
    const onMove = (m: PointerEvent) => {
      const dy = m.clientY + rows.current!.scrollTop - y0
      const to = Math.max(0, Math.min(list.symbols.length - 1, from + Math.round(dy / height)))
      drag.value = { from, to, dy }
    }
    const onEnd = (up: PointerEvent) => {
      handle.removeEventListener('pointermove', onMove)
      handle.removeEventListener('pointerup', onEnd)
      handle.removeEventListener('pointercancel', onEnd)
      const d = drag.value
      drag.value = null
      if (up.type === 'pointerup' && d && d.to !== d.from) setListSymbols(list.id, move(list.symbols, d.from, d.to))
    }
    handle.addEventListener('pointermove', onMove)
    handle.addEventListener('pointerup', onEnd)
    handle.addEventListener('pointercancel', onEnd)
  }

  return (
    <div class="watch">
      <header class="watch-head">
        <button type="button" class="list-name" title="Choose or edit lists" onClick={(e) => openLists(e.currentTarget)}>
          <b>{list.name}</b>
          <Glyph shape="chevron" />
        </button>
        {list.symbols.length > 0 && (
          <button type="button" class="text-button" aria-pressed={edit} onClick={() => (editing.value = !editing.value)}>
            {edit ? 'Done' : 'Edit'}
          </button>
        )}
        <button
          type="button"
          class="square"
          title="Add symbols"
          aria-label="Add symbols"
          onClick={() => openSearch('list')}
        >
          <Icon name="plus" />
        </button>
        <HidePanel />
      </header>
      {list.symbols.length > 1 && !edit && (
        <div class="sorts" role="group" aria-label="Sort the list">
          {SORTS.map(([by, name]) => (
            <button type="button" key={by} class="chip" aria-pressed={sort.by === by} onClick={() => setSort(pickSort(sort, by))}>
              {name}
              {sort.by === by && by !== 'own' && <span class={sort.back ? 'turned' : ''}><Glyph shape="chevron" /></span>}
            </button>
          ))}
        </div>
      )}
      {list.symbols.length === 0 ? (
        <div class="empty">
          <p>This list is empty.</p>
          <button type="button" class="button" onClick={() => openSearch('list')}>
            Add symbols
          </button>
        </div>
      ) : (
        <ul class={`rows${edit ? ' editing' : ''}${drag.value ? ' dragging' : ''}`} ref={rows}>
          {shown.map((s, i) => {
            const d = drag.value
            const style = d
              ? i === d.from
                ? { transform: `translateY(${d.dy}px)` }
                : i > d.from && i <= d.to
                  ? { transform: 'translateY(-100%)' }
                  : i < d.from && i >= d.to
                    ? { transform: 'translateY(100%)' }
                    : {}
              : {}
            return (
              <li key={s} style={style} class={d?.from === i ? 'held' : ''}>
                {edit ? (
                  <EditRow
                    symbol={s}
                    grab={(e) => startDrag(e, i)}
                    shift={(by) => {
                      const to = i + by
                      if (to >= 0 && to < list.symbols.length) setListSymbols(list.id, move(list.symbols, i, to))
                    }}
                  />
                ) : (
                  <Row symbol={s} />
                )}
              </li>
            )
          })}
        </ul>
      )}
      {!isPhone.value && list.symbols.length > 0 && !edit && <Stats symbol={activeChart.value.symbol} />}
    </div>
  )
}

const SORTS: [SortBy, string][] = [
  ['own', 'My order'],
  ['name', 'Name'],
  ['change', 'Change'],
]

function label(symbol: string): string {
  const { base, quote } = symbolParts(symbol, infoOf(symbol).value ?? undefined)
  return quote ? `${base}/${quote}` : base
}

/** As a share, since the day before; NaN until there is a price. */
function changeOf(symbol: string): number {
  const q = quoteOf(symbol).value
  return q?.open24h ? q.last / q.open24h - 1 : NaN
}

/** The last day with the live price added to it. Null until the bars are there. */
function today(symbol: string) {
  const day = daySignal(symbol).value
  if (!day) return null
  const q = quoteOf(symbol).value
  const last = q?.last ?? day.closes.at(-1)!
  return { day, q, last, low: Math.min(day.low, last), high: Math.max(day.high, last) }
}

/** The day as a small line, and under it where the price stands between the day's low and high. */
function Trend({ symbol }: { symbol: string }) {
  const t = today(symbol)
  if (!t) return <span class="trend" />
  const tone = t.q?.open24h ? (t.q.last < t.q.open24h ? 'down' : 'up') : ''
  return (
    <span class={`trend ${tone}`} aria-hidden="true">
      <svg viewBox="0 0 56 22" preserveAspectRatio="none">
        <path d={sparkPath([...t.day.closes.slice(0, -1), t.last], 56, 22)} />
      </svg>
      <span class="range">
        <i style={{ left: `${rangeAt(t.last, t.low, t.high) * 100}%` }} />
      </span>
    </span>
  )
}

/** More about the symbol on the active chart, under the list on a wide screen. */
function Stats({ symbol }: { symbol: string }) {
  const t = today(symbol)
  const long = longSignal(symbol).value
  const tick = infoOf(symbol).value?.tick ?? guessTick(t?.last ?? 1)
  // Not every source has the whole market's volume, and the figure has to say so.
  const short = countsTicks(symbol) ? 'ticks' : t?.day.partial ? 'partial' : null
  const share = (v: number | null | undefined) => (
    <dd class={v == null || Math.abs(v) < 0.00005 ? '' : v < 0 ? 'down' : 'up'}>{v == null ? '–' : formatPercent(v)}</dd>
  )
  return (
    <section class="stats" aria-label={`Figures for ${label(symbol)}`}>
      <h3>
        {label(symbol)} <small>{providerName(providerOf(symbol))}</small>
      </h3>
      {t && (
        <div class="stats-day">
          <span>
            <small>Day low</small>
            {formatPrice(t.low, tick)}
          </span>
          <span class="range">
            <i style={{ left: `${rangeAt(t.last, t.low, t.high) * 100}%` }} />
          </span>
          <span>
            <small>Day high</small>
            {formatPrice(t.high, tick)}
          </span>
        </div>
      )}
      <dl>
        <div>
          <dt>Day volume</dt>
          <dd title={short ? VOLUME[short] : undefined}>
            {t ? formatVolume(t.day.volume) : '–'}
            {short && <small> {short}</small>}
          </dd>
        </div>
        <div>
          <dt>Week</dt>
          {share(long?.week)}
        </div>
        <div>
          <dt>Month</dt>
          {share(long?.month)}
        </div>
      </dl>
    </section>
  )
}

function Row({ symbol }: { symbol: string }) {
  const info = infoOf(symbol)
  const quote = quoteOf(symbol)
  const last = useComputed(() => {
    const q = quote.value
    return q ? formatPrice(q.last, info.value?.tick ?? guessTick(q.last)) : '–'
  })
  const parts = symbolParts(symbol, info.value ?? undefined)
  return (
    <button
      type="button"
      class="row"
      aria-current={activeChart.value.symbol === symbol}
      onClick={() => {
        updateChart(activeChart.peek().id, { symbol })
        if (isPhone.peek()) screen.value = 'chart'
      }}
    >
      <span class="row-name">
        <b>
          {parts.base}
          {parts.quote && <i>/{parts.quote}</i>}
        </b>
        <small>{providerName(providerOf(symbol))}</small>
      </span>
      <Trend symbol={symbol} />
      <span class="row-price">
        <span>{last}</span>
        <Change key={symbol} symbol={symbol} />
      </span>
    </button>
  )
}

function EditRow(props: { symbol: string; grab: (e: PointerEvent) => void; shift: (by: number) => void }) {
  const name = label(props.symbol)
  return (
    <div class="row edit">
      <button
        type="button"
        class="grip"
        title="Drag to reorder"
        aria-label={`Move ${name}: drag, or press the up and down arrows`}
        onPointerDown={props.grab}
        onKeyDown={(e) => {
          const by = e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0
          if (!by) return
          e.preventDefault()
          const handle = e.currentTarget
          props.shift(by)
          // Moving the row takes the focus off its handle.
          requestAnimationFrame(() => handle.focus())
        }}
      >
        <Glyph shape="grip" />
      </button>
      <b class="row-name">{name}</b>
      <button type="button" class="square" title="Remove" aria-label={`Remove ${name}`} onClick={() => removeFromList(props.symbol)}>
        <Icon name="cross-mark" size={16} />
      </button>
    </div>
  )
}
