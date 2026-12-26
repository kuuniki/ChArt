import { infoOf } from '../data/market'
import { symbolParts } from '../lib/format'
import { gridCount, gridName, type ChartConfig, type Layout, type Links } from '../lib/workspace'
import {
  addLayout,
  deleteLayout,
  duplicateLayout,
  layout,
  layouts,
  renameLayout,
  selectLayout,
  toggleLink,
} from '../state/app'
import { askName, openMenu, screen } from '../state/ui'
import { GridPicker } from './GridPicker'
import { Glyph, Icon } from './Icon'

export const LINKS: { key: keyof Links; name: string; hint: string }[] = [
  { key: 'symbol', name: 'Symbol', hint: 'Pick once, every chart follows' },
  { key: 'tf', name: 'Timeframe', hint: 'Switch once, every chart follows' },
  { key: 'crosshair', name: 'Crosshair', hint: 'The crosshair shows at the same time on every chart' },
]

export const newLayoutPrompt = (): void =>
  askName('New layout', 'Create layout', `Layout ${layouts.peek().length + 1}`, addLayout)

export function layoutMenu(anchor: HTMLElement, l: Layout): void {
  openMenu(anchor, l.name, [
    { label: 'Rename', run: () => askName('Rename layout', 'Rename', l.name, (name) => renameLayout(l.id, name)) },
    { label: 'Duplicate', run: () => duplicateLayout(l.id) },
    { label: 'Delete', danger: true, disabled: layouts.peek().length < 2, run: () => deleteLayout(l.id) },
  ])
}

export function LayoutsScreen() {
  const current = layout.value
  return (
    <div class="page">
      <header class="page-head">
        <h1>Layouts</h1>
        <button type="button" class="square" aria-label="New layout" title="New layout" onClick={newLayoutPrompt}>
          <Icon name="plus" />
        </button>
      </header>
      <ul class="layout-list">
        {layouts.value.map((l) => (
          <li key={l.id} class={l.id === current.id ? 'on' : ''}>
            <button
              type="button"
              class="layout-open"
              aria-current={l.id === current.id}
              aria-label={`Open ${l.name}: ${gridName(l.grid)}`}
              onClick={() => {
                selectLayout(l.id)
                screen.value = 'chart'
              }}
            >
              <b>{l.name}</b>
              <Preview layout={l} />
            </button>
            <button type="button" class="square" aria-label={`Edit ${l.name}`} onClick={(e) => layoutMenu(e.currentTarget, l)}>
              <Glyph shape="more" />
            </button>
          </li>
        ))}
      </ul>
      <section class="group">
        <h2>Charts in “{current.name}”</h2>
        <GridPicker />
      </section>
      {gridCount(current.grid) > 1 && (
        <section class="group">
          <h2>Link charts</h2>
          {LINKS.filter((l) => l.key !== 'crosshair').map((l) => (
            <button type="button" key={l.key} class="switch-row" role="switch" aria-checked={current.link[l.key]} onClick={() => toggleLink(l.key)}>
              <span>
                <b>{l.name}</b>
                <small>{l.hint}</small>
              </span>
              <i class="switch" />
            </button>
          ))}
        </section>
      )}
    </div>
  )
}

/** The charts of a layout as they are arranged, each with what it shows. */
function Preview({ layout: l }: { layout: Layout }) {
  const shown = l.charts.slice(0, gridCount(l.grid))
  return (
    <span class="preview" data-grid={l.grid}>
      {shown.map((c) => (
        <Cell key={c.id} chart={c} alone={shown.length === 1} />
      ))}
    </span>
  )
}

function Cell({ chart, alone }: { chart: ChartConfig; alone: boolean }) {
  const { base, quote } = symbolParts(chart.symbol, infoOf(chart.symbol).value ?? undefined)
  return (
    <span>
      {alone && quote ? `${base}/${quote}` : base} <small>{chart.tf}</small>
    </span>
  )
}
