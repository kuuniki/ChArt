import { useEffect, useMemo, useState } from 'preact/hooks'
import { infoOf } from '../data/market'
import { MOST_BARS } from '../data/series'
import { formatDay, formatMoney, formatPercent, formatPrice, formatSpan, formatWhen, guessTick, symbolParts, type Zone } from '../lib/format'
import { isDaily, tfName, tfSeconds } from '../lib/timeframe'
import { layout, prefs, selectChart } from '../state/app'
import { controllerOf } from '../state/charts'
import { overlay } from '../state/ui'
import { Icon } from '../ui/Icon'
import { Modal } from '../ui/Modal'
import { labelOf } from './config'
import { indicators } from './engine'
import { accountOf, figuresOf, sameResults, type Point } from './results'
import { statuses } from './status'
import type { Results, Trade } from './types'

/** Trades that are listed at once. */
const PAGE = 50

/** What came of the trades of a strategy, over the bars that its chart has loaded. */
export function ResultsSheet({ chart, id }: { chart: string; id: string }) {
  const ctl = controllerOf(chart)
  const config = layout.value.charts.find((c) => c.id === chart)
  const indicator = config?.indicators.find((i) => i.id === id)
  const meta = indicator && indicators.value?.find(indicator.kind)
  const [r, setResults] = useState<Results | null>(() => ctl?.layer.results(id) ?? null)
  const [shown, setShown] = useState(PAGE)
  const [busy, setBusy] = useState(false)
  const [told, setTold] = useState('')
  useEffect(() => {
    // A script over many bars takes a moment, and the newest price moves the open trade.
    const look = () => {
      const next = ctl?.layer.results(id)
      if (next) setResults((before) => (sameResults(before, next) ? before : next))
    }
    const timer = setInterval(look, 1000)
    return () => clearInterval(timer)
  }, [ctl, id])
  const entries = useMemo(() => new Set(r && [...r.trades, ...r.open].map((t) => t.name)), [r])
  const close = () => {
    overlay.value = null
  }
  if (!ctl || !config || !indicator || !meta) return null

  const { tf, symbol } = config
  const info = infoOf(symbol).value ?? undefined
  const { base, quote } = symbolParts(symbol, info)
  const zone: Zone = isDaily(tf) ? 'utc' : prefs.value.zone
  const room = r ? Math.min(r.bars, MOST_BARS - r.bars) : 0
  const older = async () => {
    if (!r) return
    setBusy(true)
    setTold('')
    const answer = await ctl.reach(r.from - room * tfSeconds(tf))
    setBusy(false)
    if (answer === 'start') setTold('The history of this market starts here.')
    if (answer === 'failed') setTold('The older bars did not load. Try again.')
  }
  const show = (t: Trade) => {
    close()
    selectChart(chart)
    ctl.goTo(t.start)
  }
  const error = statuses.value[id]?.error

  return (
    <Modal class="sheet settings-sheet results" label={`Results of ${meta.name}`} close={close}>
      <header class="sheet-head">
        <h2>Results</h2>
        <button
          type="button"
          class="square"
          aria-label="Settings of this strategy"
          title="Settings of this strategy"
          onClick={() => {
            overlay.value = { kind: 'indicator', chart, id, back: false }
          }}
        >
          <Icon name="gear" />
        </button>
        <button type="button" class="square" aria-label="Close" title="Close" onClick={close}>
          <Icon name="multiply" />
        </button>
      </header>
      <div class="settings">
        <p class="fine results-of">
          {labelOf(meta, indicator)} on {quote ? `${base}/${quote}` : base}, {tfName(tf)}
        </p>
        {error && (
          <p class="alert" role="alert">
            {error}
          </p>
        )}
        {!r && !error && <p class="fine">Working it out…</p>}
        {r && (
          <>
            <Summary r={r} currency={info?.quote ?? quote} />
            {r.trades.length > 1 && <Account points={accountOf(r)} zone={zone} />}
            <div class="results-span">
              <p class="fine">
                {formatDay(r.from, zone)} to {formatDay(ctl.newest ?? r.from, zone)}, {r.bars.toLocaleString('en-US')} bars
              </p>
              {room > 0 && !told.startsWith('The history') && (
                <button type="button" class="button quiet" disabled={busy} onClick={() => void older()}>
                  {busy ? 'Loading…' : 'Go further back'}
                </button>
              )}
              {told && (
                <p class="fine" role="status">
                  {told}
                </p>
              )}
            </div>
            {r.open.length > 0 && <Trades title="Open now" trades={r.open} entries={entries} tick={info?.tick} zone={zone} show={show} />}
            {r.trades.length > 0 ? (
              <Trades title="Closed trades" trades={r.trades.slice(-shown).reverse()} entries={entries} tick={info?.tick} zone={zone} show={show} />
            ) : (
              <p class="fine">No trade has closed in these bars.</p>
            )}
            {r.trades.length > shown && (
              <button type="button" class="button quiet" onClick={() => setShown(shown + 4 * PAGE)}>
                Show older trades ({(r.trades.length - shown).toLocaleString('en-US')} more)
              </button>
            )}
          </>
        )}
      </div>
    </Modal>
  )
}

function Summary({ r, currency }: { r: Results; currency: string }) {
  const f = figuresOf(r)
  const n = r.trades.length
  const plain = (part: number) => (Number.isNaN(part) ? '–' : `${(part * 100).toFixed(1)}%`)
  const cells: [name: string, value: string, more: string][] = [
    ['Trades won', plain(f.won), n ? `${r.won} of ${n}` : ''],
    ['Profit factor', Number.isFinite(f.factor) ? f.factor.toFixed(2) : '–', f.factor === Infinity ? 'nothing lost' : n ? 'won for each 1 lost' : ''],
    ['Deepest fall', plain(r.drawdown_part), `${formatMoney(r.drawdown, false)} ${currency}`],
    ['Average trade', formatPercent(f.average), n ? `${formatPercent(f.worst)} to ${formatPercent(f.best)}` : ''],
    ['Buy and hold', formatPercent(r.hold), 'over the same bars'],
    ['Fees', formatMoney(r.fees, false), r.fees ? currency : 'none set'],
  ]
  return (
    <>
      <div class="results-net">
        <b data-up={r.net > 0} data-down={r.net < 0}>
          {formatPercent(r.net / r.capital)}
        </b>
        <span>
          {formatMoney(r.net)} {currency} on {formatMoney(r.capital, false)}
        </span>
      </div>
      <dl class="results-figures">
        {cells.map(([name, value, more]) => (
          <div key={name}>
            <dt>{name}</dt>
            <dd>
              <b>{value}</b>
              {more && <small>{more}</small>}
            </dd>
          </div>
        ))}
      </dl>
    </>
  )
}

/** The account over time. What the pointer is on is told above the line, where a finger does not cover it. */
function Account({ points, zone }: { points: Point[]; zone: Zone }) {
  const [at, setAt] = useState<number | null>(null)
  const { path, x, y, start } = useMemo(() => {
    const [first, last] = [points[0]!, points.at(-1)!]
    let [low, high] = [Infinity, -Infinity]
    for (const p of points) {
      low = Math.min(low, p.value)
      high = Math.max(high, p.value)
    }
    const wide = last.t - first.t || 1
    const tall = high - low || 1
    const x = (p: Point) => ((p.t - first.t) / wide) * 100
    const y = (v: number) => 4 + ((high - v) / tall) * 92
    // The account stays as it is until the next trade closes.
    const path = points.map((p, i) => (i ? `H${x(p).toFixed(2)}V${y(p.value).toFixed(2)}` : `M0 ${y(p.value).toFixed(2)}`)).join('')
    return { path, x, y, start: y(first.value) }
  }, [points])
  const on = points[at ?? points.length - 1]!
  const point = (e: PointerEvent & { currentTarget: HTMLElement }) => {
    const box = e.currentTarget.getBoundingClientRect()
    const across = ((e.clientX - box.left) / box.width) * 100
    let i = points.length - 1
    while (i > 0 && x(points[i]!) > across) i--
    setAt(i)
  }
  return (
    <figure class="results-account">
      <figcaption>
        <span>Account</span>
        <b>{formatMoney(on.value, false)}</b>
        <small>{at === null ? 'after the last trade' : at === 0 ? 'at the start' : formatWhen(on.t, zone)}</small>
      </figcaption>
      <div onPointerMove={point} onPointerDown={point} onPointerLeave={() => setAt(null)}>
        <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
          <path class="base" d={`M0 ${start.toFixed(2)}H100`} />
          <path class="line" d={path} />
        </svg>
        {at !== null && <i style={{ left: `${x(on)}%` }} />}
        {at !== null && <em style={{ left: `${x(on)}%`, top: `${y(on.value)}%` }} />}
      </div>
    </figure>
  )
}

function Trades({
  title,
  trades,
  entries,
  tick,
  zone,
  show,
}: {
  title: string
  trades: Trade[]
  /** Names of orders that open a trade. When one of those ends another, the next trade in the list says so. */
  entries: ReadonlySet<string>
  tick: number | undefined
  zone: Zone
  show: (t: Trade) => void
}) {
  return (
    <section class="group">
      <h2>{title}</h2>
      <ul class="trades">
        {trades.map((t, i) => {
          const price = (v: number) => formatPrice(v, tick ?? guessTick(v))
          return (
            <li key={`${t.start} ${t.end} ${t.name} ${i}`}>
              <button type="button" title="Show this trade on the chart" onClick={() => show(t)}>
                <span>
                  <b>{t.long ? 'Long' : 'Short'}</b> {price(t.entry)} to {price(t.exit)}
                </span>
                <b data-up={t.profit > 0} data-down={t.profit < 0}>
                  {formatPercent(t.part)}
                </b>
                <small>
                  {formatWhen(t.start, zone)}, {t.end > t.start ? formatSpan(t.end - t.start) : 'one bar'}
                  {t.exit_name && !entries.has(t.exit_name) && `, ${t.exit_name}`}
                </small>
                <small>{formatMoney(t.profit)}</small>
              </button>
            </li>
          )
        })}
      </ul>
    </section>
  )
}
