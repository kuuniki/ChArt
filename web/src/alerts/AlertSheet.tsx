import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { feedId, hoursOf, infoOf, plainId, pool, quoteOf } from '../data/market'
import { loadIndicators, indicators } from '../indicators/engine'
import { formatPrice, formatStamp, formatWhen, guessTick } from '../lib/format'
import { isDaily, isTimeframe, tfName, TIMEFRAMES, type Timeframe } from '../lib/timeframe'
import { newId } from '../lib/workspace'
import { activeChart, prefs, wantQuotes } from '../state/app'
import { alerts, nudge, removeAlert, saveAlert, tickerOf } from '../state/alerts'
import { drawingsOf } from '../state/drawings'
import { isPhone, overlay } from '../state/ui'
import { Glyph, Icon } from '../ui/Icon'
import { Modal } from '../ui/Modal'
import { appears, awayFrom, conditionOf, endOf, ENDS, grouped, indicatorChoices, keyOf, LEVEL, lineChoices, PRICE, readNumber, repeatOf, sentence, stepOf, targetsFor, TRIGGERS, triggerOf, usualMessage, waitOf, withSaved, withWait, type Choice, type Trigger } from './draft'
import type { Alert } from './types'

const MAX_MESSAGE = 200

/** The three ways of putting it that the short form offers. */
const PLAINLY: [Trigger, string][] = [
  ['any', 'Crosses'],
  ['up', 'Goes above'],
  ['down', 'Goes below'],
]

/** How an alert on this is checked, until the person says otherwise. A signal can come and go while a bar forms. */
const usualWay = ({ signal }: Choice): Pick<Alert, 'check' | 'repeat'> => ({
  check: signal && !signal.order ? 'barClose' : 'intrabar',
  repeat: { type: signal ? 'oncePerBar' : 'once' },
})

/** Makes an alert or changes one. */
export function AlertSheet({ id, price, line, indicator }: { id: string | null; price?: number; line?: string; indicator?: string }) {
  const saved = id ? alerts.value.find((a) => a.id === id) : undefined
  // What the sheet is about must not change underneath it when the list is fetched again.
  const [first] = useState(saved)
  const chart = activeChart.peek()
  const symbol = first?.symbol ?? feedId(chart.symbol, chart.ext)
  const plain = plainId(symbol)
  const onChart = chart.symbol === plain
  useEffect(() => wantQuotes([symbol]), [symbol])
  // The market's price now, as the alert will watch it. Steps and distances are measured from this.
  const market = quoteOf(symbol).value?.last ?? (onChart ? pool.get(symbol, chart.tf)?.bars.at(-1)?.[4] : undefined) ?? null
  const start = useRef<number | null>(price ?? null)
  // The level the sheet opens with is the one asked for, or the first price known. It stays, or the number would run away.
  start.current ??= market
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

  const [begin] = useState((): Choice => {
    const config = chart.indicators.find((c) => c.id === indicator)
    const own = config && lib ? indicatorChoices([config], (kind) => lib.find(kind) ?? undefined) : []
    return own[0] ?? PRICE
  })
  const [leftKey, setLeft] = useState(first ? keyOf(first.condition.left) : begin.key)
  const [trigger, setTrigger] = useState<Trigger>(first ? triggerOf(first.condition) : 'any')
  const [rightKey, setRight] = useState(first ? keyOf(first.condition.right) : line ? `drawing ${line}` : LEVEL)
  const [typed, setLevel] = useState(first?.condition.right.type === 'level' ? String(first.condition.right.value) : null)
  const [tf, setTf] = useState<Timeframe>(first && isTimeframe(first.tf) ? first.tf : chart.tf)
  const [check, setCheck] = useState<Alert['check']>(first?.check ?? usualWay(begin).check)
  const [repeat, setRepeat] = useState<Alert['repeat']>(first?.repeat ?? usualWay(begin).repeat)
  // A date that has passed would end the alert again at once.
  const kept = first?.expiresAt && first.expiresAt > Date.now() / 1000 ? first.expiresAt : null
  const [ends, setEnds] = useState(kept === null ? 'never' : 'kept')
  const [message, setMessage] = useState(first?.message ?? '')
  const [problem, setProblem] = useState('')
  const [busy, setBusy] = useState(false)
  const [more, setMore] = useState(false)
  const [typing, setTyping] = useState(false)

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
  const condition = left.signal ? appears(left.operand) : right && conditionOf(left.operand, trigger, right)
  const list = grouped(choices.filter((c) => c.operand.type !== 'drawing'))
  const off = first !== undefined && first.status !== 'active'
  // A new alert on a price needs one number. It gets a short form, with the rest a press away.
  const quick = !first && !line && !indicator && left.key === PRICE.key && !target && last !== null && market !== null
  const put = (v: number) => {
    setLevel(formatPrice(Math.max(tick, v), tick))
    setProblem('')
  }
  // The number is shown with its thousands when it is not being typed, if that loses nothing.
  const written = value !== null && !typing && readNumber(formatPrice(value, tick)) === value ? formatPrice(value, tick) : level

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
      expiresAt: endOf(ends, kept),
      message: message.trim(),
    })
    setBusy(false)
    if (failed) return setProblem(failed)
    close()
    if (!first) nudge()
  }

  const watch = (
    <select
      aria-label="What to watch"
      value={left.key}
      onChange={(e) => {
        const next = choices.find((c) => c.key === e.currentTarget.value) ?? PRICE
        setLeft(next.key)
        if (!next.signal !== !left.signal) {
          setCheck(usualWay(next).check)
          setRepeat(usualWay(next).repeat)
        }
        if (next.scale === left.scale) return
        setRight(LEVEL)
        setLevel(null)
      }}
    >
      {list.alone.map((c) => (
        <option key={c.key} value={c.key}>
          {c.label}
        </option>
      ))}
      {list.groups.map(([name, all]) => (
        <optgroup key={name} label={name}>
          {all.map((c) => (
            <option key={c.key} value={c.key}>
              {c.name}
            </option>
          ))}
        </optgroup>
      ))}
    </select>
  )
  const compare = !left.signal && targets.length > 0 && (
    <select aria-label="Compare with" value={target?.key ?? LEVEL} onChange={(e) => setRight(e.currentTarget.value)}>
      <option value={LEVEL}>{left.scale === 'price' ? 'this price' : 'this value'}</option>
      {targets.map((c) => (
        <option key={c.key} value={c.key}>
          {c.label}
        </option>
      ))}
    </select>
  )
  const summary = [
    withWait(repeat).find(([k]) => k === waitOf(repeat))?.[1],
    tf,
    ends === 'never' ? 'never ends' : ends === 'kept' ? 'has an end' : ENDS.find(([, days]) => String(days) === ends)?.[0].toLowerCase(),
  ]
    .filter(Boolean)
    .join(' · ')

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
        {quick ? (
          <section class="group quick">
            <div class="segments" role="radiogroup" aria-label="Condition">
              {PLAINLY.map(([key, name]) => (
                <button type="button" role="radio" key={key} aria-checked={trigger === key} onClick={() => setTrigger(key)}>
                  {name}
                </button>
              ))}
            </div>
            <div class="price-stepper">
              <button type="button" class="step" aria-label="Lower" onClick={() => put((value ?? market!) - stepOf(market!, tick))}>
                −
              </button>
              <label>
                <input
                  type="text"
                  inputMode="decimal"
                  autocomplete="off"
                  aria-label="Price"
                  aria-invalid={value === null && (level.trim() !== '' || problem !== '')}
                  autofocus={!isPhone.peek()}
                  value={written}
                  onFocus={(e) => {
                    const input = e.currentTarget
                    requestAnimationFrame(() => input.select())
                  }}
                  onBlur={() => setTyping(false)}
                  onInput={(e) => {
                    // From here the number is left as it is typed.
                    setTyping(true)
                    setLevel(e.currentTarget.value)
                    setProblem('')
                  }}
                />
                <small>{value === null ? 'Type a price' : awayFrom(value, market!)}</small>
              </label>
              <button type="button" class="step" aria-label="Higher" onClick={() => put((value ?? market!) + stepOf(market!, tick))}>
                +
              </button>
            </div>
            <div class="shares" role="group" aria-label="From the price now">
              {[-5, -1, 1, 5].map((p) => (
                <button type="button" key={p} class="venue" onClick={() => put(market! * (1 + p / 100))}>
                  {p > 0 ? '+' : '−'}
                  {Math.abs(p)}%
                </button>
              ))}
            </div>
            <button type="button" class="more-options" aria-expanded={more} onClick={() => setMore(!more)}>
              <span>
                More options <Glyph shape="chevron" />
              </span>
              <small>{summary}</small>
            </button>
          </section>
        ) : (
          <section class="group alert-when">
            <h2>
              Tell me when {left.group && <small>{left.group}</small>}
            </h2>
            {watch}
            {left.signal && <p class="fine">{left.signal.order ? 'As soon as the order is filled.' : 'On every bar that has this signal.'}</p>}
            {!left.signal && (
              <select aria-label="Condition" value={trigger} onChange={(e) => setTrigger(e.currentTarget.value as Trigger)}>
                {TRIGGERS.map(([key, name]) => (
                  <option key={key} value={key}>
                    {name}
                  </option>
                ))}
              </select>
            )}
            {compare}
            {!left.signal && !target && (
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
        )}
        {(!quick || more) && (
          <section class="group fields">
            {quick && (
              <div class="alert-when">
                {watch}
                {compare}
              </div>
            )}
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
              <label for="alert-repeat">Repeat</label>
              <select id="alert-repeat" value={waitOf(repeat)} onChange={(e) => setRepeat(repeatOf(e.currentTarget.value))}>
                {withWait(repeat).map(([key, name]) => (
                  <option key={key} value={key}>
                    {name}
                  </option>
                ))}
              </select>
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
            <div class="field">
              <label for="alert-end">Ends</label>
              <select id="alert-end" value={ends} onChange={(e) => setEnds(e.currentTarget.value)}>
                {kept !== null && <option value="kept">{formatWhen(kept, prefs.value.zone)}</option>}
                <option value="never">Never</option>
                {ENDS.map(([name, days]) => (
                  <option key={days} value={days}>
                    {name}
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
                placeholder={usualMessage(left) || (condition ? sentence({ condition }, tick) : 'Optional')}
                value={message}
                onInput={(e) => setMessage(e.currentTarget.value)}
              />
            </div>
            {hoursOf(plain) === 'us_stocks' && (
              <p class="fine">Checked with trades on the IEX exchange. They can differ a little from the price elsewhere.</p>
            )}
          </section>
        )}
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
