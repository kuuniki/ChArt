import { Icon } from '../../ui/Icon'
import type { DrawingLayer } from '../layer'
import { MAX_TEXT } from '../schema'
import { MANY_SWATCH, manyColors, swatchOf, TOOLS } from '../tools'
import type { Drawing, LineLook, Weight } from '../types'
import { Line, Stroke } from './Glyph'
import { Pop } from './Pop'

/** The line colours of indicators, so that a chart keeps to one palette. */
const COLORS: [string, string][] = [
  ['#ece6ee', 'Linen'],
  ['#a89fb1', 'Ash'],
  ['#e8b84a', 'Honey'],
  ['#c47901', 'Clay'],
  ['#e5657a', 'Rose'],
  ['#ffa3c1', 'Pink'],
  ['#b095ff', 'Plum'],
  ['#3790c9', 'Sky'],
  ['#49d6f6', 'Teal'],
  ['#7cc36a', 'Leaf'],
]
const WEIGHTS: Weight[] = [1, 2, 3, 4]
const SIZE_NAMES = { 1: 'Small', 2: 'Medium', 3: 'Large', 4: 'Extra large' }
const LOOKS: LineLook[] = ['solid', 'dashed', 'dotted']

/** The alert on a line. */
export interface Bell {
  set: boolean
  open: () => void
}

/** Buttons for the selected drawing: over the chart on a computer, in the bottom row on a phone. */
export function DrawStrip({ layer, d, float, bell }: { layer: DrawingLayer; d: Drawing; float?: boolean; bell?: Bell | null }) {
  const { color, width, line } = d.style
  const text = d.kind === 'text'
  const levelled = d.kind === 'fib' || d.kind === 'fibext'
  const many = manyColors(d)
  const lineName = text ? `Size: ${SIZE_NAMES[width]}` : `Line: ${width} px, ${line}`
  return (
    <div class={float ? 'draw-strip float' : 'draw-strip'} role="toolbar" aria-label={`Edit ${TOOLS[d.kind].name.toLowerCase()}`}>
      {text && (
        <Pop
          key={`text-${d.id}`}
          label="Edit text"
          face={<Icon name="input-latin-letters" />}
          disabled={d.locked}
          open={layer.writing.value === d.id}
          onClose={() => (layer.writing.value = null)}
        >
          {(close) => (
            <div class="draw-text">
              <textarea
                data-focus
                rows={3}
                maxLength={MAX_TEXT}
                aria-label="Text"
                value={d.text}
                onFocus={(e) => e.currentTarget.select()}
                onInput={(e) => layer.setText(e.currentTarget.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
                    e.preventDefault()
                    close()
                  }
                }}
              />
              <button type="button" class="draw-link" onClick={close}>
                Done
              </button>
            </div>
          )}
        </Pop>
      )}
      <Pop label="Colour" face={<span class="draw-swatch" style={{ background: swatchOf(d) }} />} disabled={d.locked}>
        <div class="draw-colors">
          {levelled && (
            <button type="button" class="draw-each" aria-pressed={many} onClick={() => layer.restyle({ many: true })}>
              <span class="draw-swatch" style={{ background: MANY_SWATCH }} />
              <span>A colour for each level</span>
            </button>
          )}
          {COLORS.map(([value, name]) => (
            <button
              type="button"
              class="draw-button"
              title={name}
              aria-label={name}
              aria-pressed={!many && color === value}
              onClick={() => layer.restyle(levelled ? { color: value, many: false } : { color: value })}
            >
              <span class="draw-swatch" style={{ background: value }} />
            </button>
          ))}
          <label class="draw-custom">
            <input
              type="color"
              value={color}
              onInput={(e) => layer.restyle(levelled ? { color: e.currentTarget.value, many: false } : { color: e.currentTarget.value })}
            />
            <span>Any colour</span>
          </label>
        </div>
      </Pop>
      <Pop
        label={lineName}
        face={text ? <b class="draw-size">{['S', 'M', 'L', 'XL'][width - 1]}</b> : <Stroke width={width} look={line} />}
        disabled={d.locked}
      >
        <div class="draw-lines">
          <div role="group" aria-label={text ? 'Size' : 'Width'}>
            {WEIGHTS.map((w) => (
              <button
                type="button"
                class="draw-button"
                aria-label={text ? SIZE_NAMES[w] : `${w} px`}
                title={text ? SIZE_NAMES[w] : `${w} px`}
                aria-pressed={width === w}
                onClick={() => layer.restyle({ width: w })}
              >
                {text ? <b class="draw-size">{['S', 'M', 'L', 'XL'][w - 1]}</b> : <Stroke width={w} look="solid" />}
              </button>
            ))}
          </div>
          {!text && (
            <div role="group" aria-label="Line style">
              {LOOKS.map((l) => (
                <button
                  type="button"
                  class="draw-button"
                  aria-label={l}
                  title={l}
                  aria-pressed={line === l}
                  onClick={() => layer.restyle({ line: l })}
                >
                  <Stroke width={2} look={l} />
                </button>
              ))}
            </div>
          )}
        </div>
      </Pop>
      {bell && (
        <button
          type="button"
          class="draw-button pick"
          title={bell.set ? 'Edit the alert on this line' : 'Alert when the price reaches this line'}
          aria-label={bell.set ? 'Edit alert' : 'New alert'}
          aria-pressed={bell.set}
          onClick={bell.open}
        >
          <Icon name="bell" />
        </button>
      )}
      <button type="button" class="draw-button" title="Duplicate (Ctrl+D)" aria-label="Duplicate" onClick={() => layer.duplicate()}>
        <Line name="copy" />
      </button>
      <button
        type="button"
        class="draw-button"
        title={d.locked ? 'Unlock' : 'Lock'}
        aria-label={d.locked ? 'Unlock' : 'Lock'}
        onClick={() => layer.toggleLock()}
      >
        <Icon name={d.locked ? 'locked' : 'unlocked'} />
      </button>
      {(float || !bell) && (
        <button
          type="button"
          class="draw-button"
          title="Hide. Bring it back from the drawings list"
          aria-label="Hide"
          onClick={() => layer.toggleHidden()}
        >
          <Icon name="eye" />
        </button>
      )}
      <button
        type="button"
        class="draw-button"
        title={d.locked ? 'Unlock it to delete it' : 'Delete (Del)'}
        aria-label="Delete"
        disabled={d.locked}
        onClick={() => layer.remove()}
      >
        <Icon name="wastebasket" />
      </button>
      {!float && (
        <button type="button" class="draw-link" onClick={() => layer.select(null)}>
          Done
        </button>
      )}
    </div>
  )
}
