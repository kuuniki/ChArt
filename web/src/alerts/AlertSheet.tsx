import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { feedId, hoursOf, infoOf, plainId, pool, quoteOf } from '../data/market'
import { loadIndicators, indicators } from '../indicators/engine'
import { formatPrice, formatStamp, guessTick } from '../lib/format'
import { isDaily, isTimeframe, tfName, TIMEFRAMES, type Timeframe } from '../lib/timeframe'
import { newId } from '../lib/workspace'
import { activeChart, prefs } from '../state/app'
import { alerts, nudge, removeAlert, saveAlert, tickerOf } from '../state/alerts'
import { drawingsOf } from '../state/drawings'
import { isPhone, overlay } from '../state/ui'
import { Icon } from '../ui/Icon'
import { Modal } from '../ui/Modal'
import { conditionOf, indicatorChoices, keyOf, LEVEL, lineChoices, PRICE, readNumber, sentence, targetsFor, TRIGGERS, triggerOf, withSaved, type Trigger } from './draft'
import type { Alert } from './types'

const MAX_MESSAGE = 200

/** Makes an alert or changes one. */
export function AlertSheet({ id, price, line }: { id: string | null; price?: number; line?: string }) {
  const saved = id ? alerts.value.find((a) => a.id === id) : undefined
  // What the sheet is about must not change underneath it when the list is fetched again.
  const [first] = useState(saved)
  const chart = activeChart.peek()
  const symbol = first?.symbol ?? feedId(chart.symbol, chart.ext)
  const plain = plainId(symbol)
  const onChart = chart.symbol === plain
  const start = useRef<number | null>(price ?? null)
  // The first price that is known stays, or the number would run away while someone reads it.
  start.current ??= quoteOf(plain).value?.last ?? (onChart ? pool.get(symbol, chart.tf)?.bars.at(-1)?.[4] : undefined) ?? null
  const last = start.current
  const tick = infoOf(plain).value?.tick ?? guessTick(last ?? 1)
  const lib = indicators.value
  useEffect(() => void loadIndicators(), [])

  const choices = useMemo(() => {
    const lines = onChart
      ? lineChoices(drawingsOf(plain).drawings, chart.log, tick, (t) => formatStamp(t, prefs.peek().zone, isDaily(chart.tf)))
      : []
    const plotted = onChart && lib ? indicatorChoices(chart.indicators, (kind) => lib.find(kind) ?? undefined) : []
    return withSaved([PRICE, ...plotted, ...lines], first?.condition)
  }, [lib, tick])

  const [leftKey, setLeft] = useState(first ? keyOf(first.condition.left) : PRICE.key)
  const [trigger, setTrigger] = useState<Trigger>(first ? triggerOf(first.condition) : 'any')
  const [rightKey, setRight] = useState(first ? keyOf(first.condition.right) : line ? `drawing ${line}` : LEVEL)
  const [typed, setLevel] = useState(first?.condition.right.type === 'level' ? String(first.condition.right.value) : null)
  const [tf, setTf] = useState<Timeframe>(first && isTimeframe(first.tf) ? first.tf : chart.tf)
  const [check, setCheck] = useState<Alert['check']>(first?.check ?? 'intrabar')
  const [repeat, setRepeat] = useState<Alert['repeat']>(first?.repeat ?? { type: 'once' })
  const [message, setMessage] = useState(first?.message ?? '')
  const [problem, setProblem] = useState('')
  const [busy, setBusy] = useState(false)

  const close = () => {
    overlay.value = null
  }
  // A saved indicator is found once the library has loaded; until then the price stands in for it.
  const left = choices.find((c) => c.key === leftKey) ?? PRICE
  const targets = targetsFor(left, choices)
  const target = rightKey === LEVEL ? null : (targets.find((c) => c.key === rightKey) ?? null)
  // 50,000 means nothing for RSI, so its own usual level takes its place.
  const usual = left.scale !== 'price' ? String(Math.max(0, ...left.levels)) : last === null ? '' : formatPrice(last, tick).replaceAll(',', '')
  const level = typed ?? usual
  const value = readNumber(level)
  const right = target ? target.operand : value === null ? null : ({ type: 'level', value } as const)
  const condition = right && conditionOf(left.operand, trigger, right)
  const off = first !== undefined && first.status !== 'active'

  const save = async () => {
    if (!condition || busy) {
      if (!condition) setProblem('Type a number first.')
      return
    }
    setBusy(true)
    const failed = await saveAlert({
      id: first?.id ?? newId(),
      name: first?.name ?? '',
      ticker: tickerOf(plain),
      symbol,
      tf,
      condition,
      check,
      repeat,
      expiresAt: null,
      message: message.trim(),
    })
    setBusy(false)
    if (failed) return setProblem(failed)
    close()
    if (!first) nudge()
  }

  return (
    <Modal class="sheet settings-sheet alert-sheet" label={first ? 'Edit alert' : 'New alert'} close={close}>
      <header class="sheet-head">
        <h2>
          {first ? 'Edit alert' : 'New alert'} <small>{tickerOf(plain)}</small>
        </h2>
        <button type="button" class="square" aria-label="Close" title="Close" onClick={close}>
          <Icon name="multiply" />
        </button>
      </header>
      <form
        class="settings"
        id="alert-form"
        onSubmit={(e) => {
          e.preventDefault()
          void save()
        }}
      >
        <section class="group alert-when">
          <h2>Tell me when</h2>
          <select
            aria-label="What to watch"
            value={left.key}
            onChange={(e) => {
              const next = choices.find((c) => c.key === e.currentTarget.value) ?? PRICE
              setLeft(next.key)
              if (next.scale === left.scale) return
              setRight(LEVEL)
              setLevel(null)
            }}
          >
            {choices
              .filter((c) => c.operand.type !== 'drawing')
              .map((c) => (
                <option key={c.key} value={c.key}>
                  {c.label}
                </option>
              ))}
          </select>
          <select aria-label="Condition" value={trigger} onChange={(e) => setTrigger(e.currentTarget.value as Trigger)}>
            {TRIGGERS.map(([key, name]) => (
              <option key={key} value={key}>
                {name}
              </option>
            ))}
          </select>
          {targets.length > 0 && (
            <select aria-label="Compare with" value={target?.key ?? LEVEL} onChange={(e) => setRight(e.currentTarget.value)}>
              <option value={LEVEL}>{left.scale === 'price' ? 'this price' : 'this value'}</option>
              {targets.map((c) => (
                <option key={c.key} value={c.key}>
                  {c.label}
                </option>
              ))}
            </select>
          )}
          {!target && (
            <input
              type="text"
              inputMode={left.scale === 'price' ? 'decimal' : 'text'}
              autocomplete="off"
              aria-label={left.scale === 'price' ? 'Price' : 'Value'}
              aria-invalid={value === null && (level.trim() !== '' || problem !== '')}
              autofocus={!isPhone.peek()}
              value={level}
              onFocus={(e) => e.currentTarget.select()}
              onInput={(e) => {
                setLevel(e.currentTarget.value)
                setProblem('')
              }}
            />
          )}
        </section>
        <section class="group fields">
          <div class="field">
            <span id="alert-check">Check</span>
            <div class="segments" role="radiogroup" aria-labelledby="alert-check">
              <button type="button" role="radio" aria-checked={check === 'intrabar'} onClick={() => setCheck('intrabar')}>
                Right away
              </button>
              <button type="button" role="radio" aria-checked={check === 'barClose'} onClick={() => setCheck('barClose')}>
                At bar close
              </button>
            </div>
          </div>
          <div class="field">
            <span id="alert-repeat">Repeat</span>
            <div class="segments" role="radiogroup" aria-labelledby="alert-repeat">
              <button type="button" role="radio" aria-checked={repeat.type === 'once'} onClick={() => setRepeat({ type: 'once' })}>
                Only once
              </button>
              <button type="button" role="radio" aria-checked={repeat.type !== 'once'} onClick={() => setRepeat({ type: 'oncePerBar' })}>
                Once per bar
              </button>
            </div>
          </div>
          <div class="field">
            <label for="alert-tf">Timeframe</label>
            <select id="alert-tf" value={tf} onChange={(e) => setTf(e.currentTarget.value as Timeframe)}>
              {TIMEFRAMES.map((t) => (
                <option key={t} value={t}>
                  {tfName(t)}
                </option>
              ))}
            </select>
          </div>
          <div class="alert-message">
            <label for="alert-message">Message</label>
            <input
              id="alert-message"
              type="text"
              autocomplete="off"
              maxLength={MAX_MESSAGE}
              placeholder={condition ? sentence({ condition }, tick) : 'Optional'}
              value={message}
              onInput={(e) => setMessage(e.currentTarget.value)}
            />
          </div>
          {hoursOf(plain) === 'us_stocks' && (
            <p class="fine">Checked with trades on the IEX exchange. They can differ a little from the price elsewhere.</p>
          )}
        </section>
      </form>
      <footer class="sheet-foot">
        {first && (
          <button
            type="button"
            class="text-button danger"
            onClick={() => {
              close()
              void removeAlert(first.id)
            }}
          >
            Delete
          </button>
        )}
        <span class="alert-problem" role="alert">
          {problem}
        </span>
        <button type="submit" form="alert-form" class="button" disabled={busy}>
          {!first ? 'Set alert' : off ? 'Save and turn on' : 'Save'}
        </button>
      </footer>
    </Modal>
  )
}
