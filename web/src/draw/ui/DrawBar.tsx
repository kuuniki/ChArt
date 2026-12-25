import { useEffect, useRef } from 'preact/hooks'
import { Icon } from '../../ui/Icon'
import { KEYS, type DrawingLayer } from '../layer'
import { swatchOf, TOOLS } from '../tools'
import type { Drawing, Kind } from '../types'
import { Line, ToolIcon } from './Glyph'
import { Pop } from './Pop'

const GROUPS: { name: string; kinds: Kind[] }[] = [
  { name: 'Lines', kinds: ['trend', 'ray', 'extended', 'hline', 'hray', 'vline', 'channel'] },
  { name: 'Fibonacci', kinds: ['fib', 'fibext'] },
  { name: 'Trade and measure', kinds: ['long', 'short', 'measure'] },
  { name: 'Shapes and notes', kinds: ['rect', 'arrow', 'brush', 'text'] },
]

const titleOf = (k: Kind): string => {
  const key = Object.keys(KEYS).find((c) => KEYS[c] === k)
  return key ? `${TOOLS[k].name} (Alt+${key.toUpperCase()})` : TOOLS[k].name
}

/** A tall strip of every tool, beside the charts. */
export function DrawBar({ layer }: { layer: DrawingLayer }) {
  const tool = layer.tool.value
  const store = layer.store.value
  return (
    <div class="draw-bar" role="toolbar" aria-label="Drawing tools" aria-orientation="vertical">
      <div class="draw-group">
        <button
          type="button"
          class="draw-button"
          title="Select and move (Esc)"
          aria-label="Select and move"
          aria-pressed={tool === null}
          onClick={() => layer.pickTool(null)}
        >
          <ToolIcon kind={null} />
        </button>
      </div>
      {GROUPS.map((g) => (
        <div class="draw-group" role="group" aria-label={g.name} key={g.name}>
          {g.kinds.map((k) => (
            <button
              type="button"
              class="draw-button pick"
              key={k}
              title={titleOf(k)}
              aria-label={TOOLS[k].name}
              aria-pressed={tool === k}
              disabled={!store}
              onClick={() => layer.pickTool(k)}
            >
              <ToolIcon kind={k} />
            </button>
          ))}
        </div>
      ))}
      <Helpers layer={layer} />
    </div>
  )
}

/** The phone's row: one button opens a sheet with the names of all tools. */
export function DrawRow({ layer, close }: { layer: DrawingLayer; close: () => void }) {
  return (
    <div class="draw-row-bar" role="toolbar" aria-label="Drawing tools">
      <Pop
        class="draw-pick"
        label="Drawing tools"
        face={
          <>
            <ToolIcon kind="trend" />
            <span>Tools</span>
          </>
        }
        disabled={!layer.store.value}
      >
        {(shut) => (
          <div class="draw-sheet">
            {GROUPS.map((g) => (
              <section key={g.name}>
                <h3>{g.name}</h3>
                <div>
                  {g.kinds.map((k) => (
                    <button
                      type="button"
                      class="draw-item"
                      key={k}
                      onClick={() => {
                        layer.pickTool(k)
                        shut()
                      }}
                    >
                      <ToolIcon kind={k} />
                      <span>{TOOLS[k].name}</span>
                    </button>
                  ))}
                </div>
              </section>
            ))}
          </div>
        )}
      </Pop>
      <Helpers layer={layer} />
      <button type="button" class="draw-link" onClick={close}>
        Done
      </button>
    </div>
  )
}

function Helpers({ layer }: { layer: DrawingLayer }) {
  void layer.revision.value
  const store = layer.store.value
  const magnet = layer.magnet.value
  return (
    <div class="draw-group">
      <button
        type="button"
        class="draw-button"
        title="Magnet: snap to open, high, low and close"
        aria-label="Magnet"
        aria-pressed={magnet}
        onClick={() => (layer.magnet.value = !magnet)}
      >
        <Icon name="magnet" />
      </button>
      <button
        type="button"
        class="draw-button"
        title="Undo (Ctrl+Z)"
        aria-label="Undo"
        disabled={layer.placed.value === 0 && !store?.canUndo}
        onClick={() => layer.undo()}
      >
        <Line name="undo" />
      </button>
      <button type="button" class="draw-button" title="Redo (Ctrl+Shift+Z)" aria-label="Redo" disabled={!store?.canRedo} onClick={() => layer.redo()}>
        <Line name="redo" />
      </button>
      <Pop label="Drawings on this symbol" face={<Icon name="card-index-dividers" />} disabled={!store}>
        {(close) => <DrawingList layer={layer} close={close} />}
      </Pop>
    </div>
  )
}

/** What to press next, while a tool is active. */
export function ToolHint({ layer, kind, float }: { layer: DrawingLayer; kind: Kind; float?: boolean }) {
  const { name, clicks } = TOOLS[kind]
  const step = clicks === 'free' ? 'draw on the chart' : clicks === 1 ? 'press the chart' : `point ${layer.placed.value + 1} of ${clicks}`
  return (
    <div class={float ? 'draw-hint float' : 'draw-hint'} role="status">
      {!float && <ToolIcon kind={kind} />}
      <span>
        {name}: {step}
      </span>
      <button type="button" class="draw-link" onClick={() => layer.pickTool(null)}>
        {clicks === 'free' ? 'Done' : 'Cancel'}
      </button>
    </div>
  )
}

const nameOf = (d: Drawing): string =>
  d.kind === 'text' && d.text.trim() ? d.text.trim().split('\n')[0]! : TOOLS[d.kind].name

function DrawingList({ layer, close }: { layer: DrawingLayer; close: () => void }) {
  void layer.revision.value
  const store = layer.store.value
  const list = [...(store?.drawings ?? [])].reverse()
  const top = useRef<HTMLUListElement>(null)
  useEffect(() => top.current?.querySelector('[aria-pressed=true]')?.scrollIntoView({ block: 'nearest' }), [])
  if (!store || list.length === 0) return <p class="draw-empty">No drawings on this symbol yet. Pick a tool to add one.</p>
  const anyHidden = list.some((d) => d.hidden)
  return (
    <div class="draw-list">
      <ul ref={top}>
        {list.map((d) => (
          <li key={d.id} class={d.hidden ? 'off' : ''}>
            <button
              type="button"
              class="draw-item"
              aria-pressed={layer.selectedId.value === d.id}
              disabled={d.hidden}
              onClick={() => {
                layer.reveal(d.id)
                close()
              }}
            >
              <span class="draw-dot" style={{ background: swatchOf(d) }} />
              <span>{nameOf(d)}</span>
            </button>
            <button
              type="button"
              class="draw-button eye"
              aria-label={d.hidden ? `Show ${nameOf(d)}` : `Hide ${nameOf(d)}`}
              title={d.hidden ? 'Show' : 'Hide'}
              aria-pressed={!d.hidden}
              onClick={() => layer.toggleHidden(d.id)}
            >
              <Icon name="eye" />
            </button>
            <button
              type="button"
              class="draw-button"
              aria-label={d.locked ? `Unlock ${nameOf(d)}` : `Lock ${nameOf(d)}`}
              title={d.locked ? 'Unlock' : 'Lock'}
              onClick={() => layer.toggleLock(d.id)}
            >
              <Icon name={d.locked ? 'locked' : 'unlocked'} />
            </button>
          </li>
        ))}
      </ul>
      <footer>
        <button type="button" class="draw-link" onClick={() => store.updateAll({ hidden: !anyHidden })}>
          {anyHidden ? 'Show all' : 'Hide all'}
        </button>
        <button
          type="button"
          class="draw-link danger"
          onClick={() => {
            layer.removeAll()
            close()
          }}
        >
          Delete all
        </button>
      </footer>
    </div>
  )
}
