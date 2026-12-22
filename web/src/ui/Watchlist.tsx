import { useComputed, useSignal } from '@preact/signals'
import { useRef } from 'preact/hooks'
import { Change } from '../chart/ChartPane'
import { infoOf, providerName, providerOf, quoteOf } from '../data/market'
import { formatPrice, guessTick, symbolParts } from '../lib/format'
import { move } from '../lib/workspace'
import {
  activeChart,
  addList,
  deleteList,
  lists,
  removeFromList,
  renameList,
  selectList,
  setListSymbols,
  updateChart,
  watchlist,
} from '../state/app'
import { askName, isPhone, openMenu, openSearch, screen } from '../state/ui'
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
      </header>
      {list.symbols.length === 0 ? (
        <div class="empty">
          <p>This list is empty.</p>
          <button type="button" class="button" onClick={() => openSearch('list')}>
            Add symbols
          </button>
        </div>
      ) : (
        <ul class={`rows${edit ? ' editing' : ''}${drag.value ? ' dragging' : ''}`} ref={rows}>
          {list.symbols.map((s, i) => {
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
                    first={i === 0}
                    last={i === list.symbols.length - 1}
                    grab={(e) => startDrag(e, i)}
                    shift={(by) => setListSymbols(list.id, move(list.symbols, i, i + by))}
                  />
                ) : (
                  <Row symbol={s} />
                )}
              </li>
            )
          })}
        </ul>
      )}
    </div>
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
      <span class="row-price">
        <span>{last}</span>
        <Change key={symbol} symbol={symbol} />
      </span>
    </button>
  )
}

function EditRow(props: {
  symbol: string
  first: boolean
  last: boolean
  grab: (e: PointerEvent) => void
  shift: (by: number) => void
}) {
  const parts = symbolParts(props.symbol, infoOf(props.symbol).value ?? undefined)
  const label = parts.quote ? `${parts.base}/${parts.quote}` : parts.base
  return (
    <div class="row edit">
      <span class="grip" title="Drag to reorder" onPointerDown={props.grab}>
        <Glyph shape="grip" />
      </span>
      <b class="row-name">{label}</b>
      <button type="button" class="square" disabled={props.first} title="Move up" aria-label={`Move ${label} up`} onClick={() => props.shift(-1)}>
        <Icon name="up-arrow" size={18} />
      </button>
      <button type="button" class="square" disabled={props.last} title="Move down" aria-label={`Move ${label} down`} onClick={() => props.shift(1)}>
        <Icon name="down-arrow" size={18} />
      </button>
      <button type="button" class="square" title="Remove" aria-label={`Remove ${label}`} onClick={() => removeFromList(props.symbol)}>
        <Icon name="cross-mark" size={16} />
      </button>
    </div>
  )
}
