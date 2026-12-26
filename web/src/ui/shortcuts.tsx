import { signal } from '@preact/signals'
import { tfName, typedTimeframe } from '../lib/timeframe'
import { activeChart, device, maximised, stepSymbol, toggleSide, updateChart } from '../state/app'
import { activeController } from '../state/charts'
import { activeLayer, aimedPrice } from '../state/drawings'
import { endReplay, picking, pickReplay, playPause, replay, stepReplay } from '../state/replay'
import { covered, isPhone, openSearch, overlay } from '../state/ui'
import { takePicture } from '../chart/actions'
import { Icon } from './Icon'
import { Modal } from './Modal'

/** How long to wait for another digit before a timeframe is used. */
const PAUSE_MS = 900
const typed = signal('')
let timer = 0

function type(text: string): void {
  clearTimeout(timer)
  typed.value = text
  if (text) timer = window.setTimeout(useTyped, PAUSE_MS)
}

function useTyped(): void {
  const tf = typedTimeframe(typed.peek())
  type('')
  if (tf) updateChart(activeChart.peek().id, { tf })
}

/** What is being typed, and the bars it stands for. */
export function TypedTimeframe() {
  const text = typed.value
  if (!text) return null
  const tf = typedTimeframe(text)
  return (
    <div class="typed" role="status">
      <b>{text}</b>
      <span>{tf ? tfName(tf) : 'No such bars'}</span>
    </div>
  )
}

export function onKey(e: KeyboardEvent): void {
  if (covered.peek() || e.defaultPrevented) return
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'k') {
    overlay.value = { kind: 'commands' }
    return e.preventDefault()
  }
  if (activeLayer.peek()?.key(e)) return e.preventDefault()
  const field = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement
  if (field || e.ctrlKey || e.metaKey) return
  // The browser closes an open panel on Escape, and nothing behind it.
  if (document.querySelector(':popover-open')) return
  if (e.altKey ? withAlt(e.code) : plain(e)) e.preventDefault()
}

function withAlt(code: string): boolean {
  if (code === 'KeyA') {
    const price = aimedPrice()
    overlay.value = { kind: 'alert', id: null, ...(price === null ? {} : { price }) }
  } else if (code === 'KeyI') {
    const { id, flip } = activeChart.peek()
    updateChart(id, { flip: !flip })
  } else if (code === 'KeyG') overlay.value = { kind: 'goto' }
  else if (code === 'KeyP') replay.peek() ? endReplay() : pickReplay()
  else if (code === 'KeyC') void takePicture()
  else return false
  return true
}

function plain(e: KeyboardEvent): boolean {
  const { key } = e
  const ctl = activeController.peek()
  const digits = typed.peek()
  if (digits) {
    if (key === 'Enter') return useTyped(), true
    if (key === 'Escape') return type(''), true
    if (key === 'Backspace') return type(digits.slice(0, -1)), true
    if (/^\d$/.test(digits.slice(-1)) && /^[mhdw]$/i.test(key)) return type(digits + key.toLowerCase()), true
  }
  if (/^\d$/.test(key) && !(key === '0' && !digits)) return type((digits + key).slice(0, 4)), true
  if (key === 'Escape') {
    if (picking.peek()) picking.value = false
    else if (maximised.peek()) maximised.value = null
    else return false
  } else if (key === ' ') {
    // A focused button is pressed by the space bar.
    if (!replay.peek() || e.target instanceof HTMLButtonElement) return false
    playPause()
  } else if (key === 'ArrowLeft' || key === 'ArrowRight') {
    const by = key === 'ArrowLeft' ? -1 : 1
    if (replay.peek()) stepReplay(by)
    else ctl?.scroll(by * (e.shiftKey ? 20 : 3))
  } else if (key === 'ArrowUp' || key === 'ArrowDown') stepSymbol(key === 'ArrowUp' ? -1 : 1)
  else if (key === '+' || key === '=') ctl?.zoom(1.25)
  else if (key === '-') ctl?.zoom(0.8)
  else if (key === 'End') ctl?.toLatest()
  else if (key === '?') overlay.value = { kind: 'shortcuts' }
  else if (key === '[') {
    if (isPhone.peek()) return false
    toggleSide(device.peek().side)
  }
  else if (key === '/') overlay.value = { kind: 'indicators' }
  else if (/^[a-z]$/i.test(key)) openSearch('chart', key.toUpperCase())
  else return false
  return true
}

const GROUPS: { name: string; keys: [what: string, ...keys: string[]][] }[] = [
  {
    name: 'Chart',
    keys: [
      ['Open, alert, layout and more', 'Ctrl K'],
      ['Change symbol', 'A to Z'],
      ['Change timeframe', '15', '60', '4H', '1D'],
      ['Previous or next in the watchlist', '↑', '↓'],
      ['Hide or show the side panel', '['],
      ['Scroll', '←', '→'],
      ['Zoom', '+', '−'],
      ['Flip upside down', 'Alt I'],
      ['Newest bar', 'End'],
      ['Go to a date', 'Alt G'],
      ['Indicators', '/'],
      ['New alert at the mouse', 'Alt A'],
      ['Picture', 'Alt C'],
    ],
  },
  {
    name: 'Bar replay',
    keys: [
      ['Start or end', 'Alt P'],
      ['Play or pause', 'Space'],
      ['One bar back or on', '←', '→'],
    ],
  },
  {
    name: 'Drawing',
    keys: [
      ['Trend line', 'Alt T'],
      ['Horizontal line', 'Alt H'],
      ['Vertical line', 'Alt V'],
      ['Rectangle', 'Alt R'],
      ['Fib retracement', 'Alt F'],
      ['Long or short position', 'Alt L', 'Alt S'],
      ['Measure', 'Alt M'],
      ['Undo or redo', 'Ctrl Z', 'Ctrl Y'],
      ['Copy the selected one', 'Ctrl D'],
      ['Remove the selected one', 'Delete'],
    ],
  },
]

export function ShortcutSheet() {
  const close = () => {
    overlay.value = null
  }
  return (
    <Modal class="sheet shortcuts" label="Keyboard shortcuts" close={close}>
      <header class="sheet-head">
        <h2>Keyboard shortcuts</h2>
        <button type="button" class="square" aria-label="Close" title="Close" onClick={close}>
          <Icon name="multiply" />
        </button>
      </header>
      <div class="shortcut-groups">
        {GROUPS.map((g) => (
          <section key={g.name}>
            <h3>{g.name}</h3>
            <dl>
              {g.keys.map(([what, ...keys]) => (
                <div key={what}>
                  <dt>{what}</dt>
                  <dd>
                    {keys.map((k) => (
                      <kbd key={k}>{k}</kbd>
                    ))}
                  </dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>
    </Modal>
  )
}
