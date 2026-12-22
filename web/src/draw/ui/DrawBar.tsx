import type { DrawingLayer } from '../layer'
import { TOOLS } from '../tools'
import type { Drawing, Kind } from '../types'
import { Fluent, Line, ToolIcon } from './Glyph'
import { Pop } from './Pop'

const GROUPS: { name: string; kinds: Kind[] }[] = [
  { name: 'Lines', kinds: ['trend', 'ray', 'extended', 'hline', 'hray', 'vline', 'channel'] },
  { name: 'Fibonacci', kinds: ['fib', 'fibext'] },
  { name: 'Trade and measure', kinds: ['long', 'short', 'measure'] },
  { name: 'Shapes and notes', kinds: ['rect', 'arrow', 'brush', 'text'] },
]

/**
 * The drawing tools. A tall strip of single buttons for a desktop chart; with `compact`, a short row
 * whose first button opens a grid of named tools for a phone.
 */
export function DrawBar({ layer, compact = false }: { layer: DrawingLayer; compact?: boolean }) {
  void layer.revision.value
  const store = layer.store.value
  const tool = layer.tool.value
  const magnet = layer.magnet.value
  const undo = layer.placed.value > 0 || (store?.canUndo ?? false)
  return (
    <div class={`draw-bar${compact ? ' compact' : ''}`} role="toolbar" aria-label="Drawing tools" aria-orientation={compact ? 'horizontal' : 'vertical'}>
      {compact ? (
        <Pop
          label={tool ? `Drawing tool: ${TOOLS[tool].name}` : 'Drawing tools'}
          face={<ToolIcon kind={tool ?? 'trend'} />}
          pressed={tool !== null}
          disabled={!store}
        >
          {(close) => (
            <div class="draw-sheet">
              {GROUPS.map((g) => (
                <section>
                  <h3>{g.name}</h3>
                  <div>
                    {g.kinds.map((k) => (
                      <button
                        type="button"
                        class="draw-row"
                        aria-pressed={tool === k}
                        onClick={() => {
                          layer.pickTool(k)
                          close()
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
      ) : (
        <>
          <button
            type="button"
            class="draw-button"
            title="Select and pan (Esc)"
            aria-label="Select and pan"
            aria-pressed={tool === null}
            onClick={() => layer.pickTool(null)}
          >
            <ToolIcon kind={null} />
          </button>
          {GROUPS.map((g) => (
            <div class="draw-group" role="group" aria-label={g.name}>
              {g.kinds.map((k) => (
                <button
                  type="button"
                  class="draw-button"
                  title={TOOLS[k].name}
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
        </>
      )}
      <div class="draw-group">
        <button
          type="button"
          class="draw-button"
          title="Magnet: snap to open, high, low and close"
          aria-label="Magnet"
          aria-pressed={magnet}
          onClick={() => (layer.magnet.value = !magnet)}
        >
          <Fluent name="magnet" />
        </button>
        <button type="button" class="draw-button" title="Undo (Ctrl+Z)" aria-label="Undo" disabled={!undo} onClick={() => layer.undo()}>
          <Line name="undo" />
        </button>
        <button
          type="button"
          class="draw-button"
          title="Redo (Ctrl+Shift+Z)"
          aria-label="Redo"
          disabled={!store?.canRedo}
          onClick={() => layer.redo()}
        >
          <Line name="redo" />
        </button>
        <Pop label="Drawings on this symbol" face={<Fluent name="card-index-dividers" />} disabled={!store}>
          {(close) => <DrawingList layer={layer} close={close} />}
        </Pop>
      </div>
      {tool && <ToolHint layer={layer} kind={tool} />}
    </div>
  )
}

function ToolHint({ layer, kind }: { layer: DrawingLayer; kind: Kind }) {
  const { name, clicks } = TOOLS[kind]
  const step = clicks === 'free' ? 'draw on the chart' : clicks === 1 ? 'place it on the chart' : `point ${layer.placed.value + 1} of ${clicks}`
  return (
    <div class="draw-hint" role="status">
      <span>
        {name}: {step}
      </span>
      <button type="button" class="draw-link" onClick={() => layer.pickTool(null)}>
        {clicks === 'free' ? 'Done' : 'Cancel'}
      </button>
    </div>
  )
}

const nameOf = (d: Drawing): string => (d.kind === 'text' && d.text.trim() ? d.text.trim().split('\n')[0]! : TOOLS[d.kind].name)

function DrawingList({ layer, close }: { layer: DrawingLayer; close: () => void }) {
  const store = layer.store.value
  const list = [...(store?.drawings ?? [])].reverse()
  if (!store || list.length === 0) return <p class="draw-empty">No drawings on this symbol yet. Pick a tool to add one.</p>
  const anyHidden = list.some((d) => d.hidden)
  return (
    <div class="draw-list">
      <ul>
        {list.map((d) => (
          <li key={d.id} class={d.hidden ? 'off' : ''}>
            <button
              type="button"
              class="draw-row"
              aria-pressed={layer.selectedId.value === d.id}
              disabled={d.hidden}
              onClick={() => {
                layer.reveal(d.id)
                close()
              }}
            >
              <span class="draw-dot" style={{ background: d.style.color }} />
              <span>{nameOf(d)}</span>
            </button>
            <button
              type="button"
              class={`draw-button${d.hidden ? ' struck' : ''}`}
              aria-label={d.hidden ? `Show ${nameOf(d)}` : `Hide ${nameOf(d)}`}
              title={d.hidden ? 'Show' : 'Hide'}
              onClick={() => layer.toggleHidden(d.id)}
            >
              <Fluent name="eye" />
            </button>
            <button
              type="button"
              class="draw-button"
              aria-label={d.locked ? `Unlock ${nameOf(d)}` : `Lock ${nameOf(d)}`}
              title={d.locked ? 'Unlock' : 'Lock'}
              onClick={() => layer.toggleLock(d.id)}
            >
              <Fluent name={d.locked ? 'locked' : 'unlocked'} />
            </button>
          </li>
        ))}
      </ul>
      <footer>
        <button type="button" class="draw-link" onClick={() => store.updateAll({ hidden: !anyHidden })}>
          {anyHidden ? 'Show all' : 'Hide all'}
        </button>
        <button type="button" class="draw-link danger" onClick={() => store.clear()}>
          Delete all
        </button>
      </footer>
    </div>
  )
}
