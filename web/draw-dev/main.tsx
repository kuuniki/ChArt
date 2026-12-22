import '@fontsource-variable/atkinson-hyperlegible-next'
import { CandlestickSeries, ColorType, createChart, PriceScaleMode, type UTCTimestamp } from 'lightweight-charts'
import { render } from 'preact'
import { useEffect, useRef, useState } from 'preact/hooks'
import { DrawBar, DrawingLayer, DrawingStore, DrawStrip, emptyDoc, parseDocText, type BarLike } from '../src/draw/index'
import '../src/draw/draw.css'
import './dev.css'

const TF: Record<string, number> = { '15m': 900, '1h': 3600, '4h': 14400, '1D': 86400, '1W': 604800 }
const SYMBOL = 'demo:BTC-USD'
const KEY = 'draw-dev'
const params = new URLSearchParams(location.search)
const FIRST_MONDAY = 4 * 86400

// Repeatable random walk, 15m bars, ending at a fixed time so tests can rely on it.
function base(): BarLike[] {
  let seed = 7
  const rnd = () => (seed = (seed * 16807) % 2147483647) / 2147483647
  const out: BarLike[] = []
  let c = 64000
  const start = 1790812800 // a Thursday, 00:00 UTC
  for (let i = 0; i < 9000; i++) {
    const o = c
    c = Math.round((o + (rnd() - 0.499) * 260) * 100) / 100
    const h = Math.max(o, c) + Math.round(rnd() * 9000) / 100
    const l = Math.min(o, c) - Math.round(rnd() * 9000) / 100
    out.push([start + i * 900, o, h, l, c, 1])
  }
  return out
}
function fold(bars: readonly BarLike[], size: number): BarLike[] {
  const out: BarLike[] = []
  for (const [t, o, h, l, c] of bars) {
    const origin = size === 604800 ? FIRST_MONDAY : 0
    const at = Math.floor((t - origin) / size) * size + origin
    const last = out[out.length - 1]
    if (last && last[0] === at) out[out.length - 1] = [at, last[1], Math.max(last[2], h), Math.min(last[3], l), c, 1]
    else out.push([at, o, h, l, c, 1])
  }
  return out
}
const BASE = base()

const saved = params.has('fresh') ? null : localStorage.getItem(KEY)
const parsed = saved ? parseDocText(saved, SYMBOL) : null
if (parsed && !parsed.ok) console.warn('Saved drawings were not loaded:', parsed.error)
const store = new DrawingStore(parsed?.ok ? parsed.doc : emptyDoc(SYMBOL))
let saves = 0
store.subscribe(({ reason }) => {
  if (reason === 'preview' || reason === 'load') return
  saves++
  localStorage.setItem(KEY, JSON.stringify(store.toDoc()))
})

const phone = matchMedia('(max-width: 700px)').matches
const panes: unknown[] = []

function Pane({ tf, onLayer }: { tf: string; onLayer?: (l: DrawingLayer) => void }) {
  const host = useRef<HTMLDivElement>(null)
  const [layer, setLayer] = useState<DrawingLayer | null>(null)
  const live = useRef({ bars: [] as BarLike[], size: 900, set: () => {} })

  useEffect(() => {
    const chart = createChart(host.current!, {
      autoSize: true,
      layout: { background: { type: ColorType.Solid, color: '#1b1820' }, textColor: '#a89fb1', fontFamily: "'Atkinson Hyperlegible Next Variable', sans-serif" },
      grid: { vertLines: { color: '#29242f' }, horzLines: { color: '#29242f' } },
      crosshair: { mode: 0 },
      timeScale: { rightOffset: 8, timeVisible: true, borderColor: '#383241' },
      rightPriceScale: { borderColor: '#383241', mode: params.has('log') ? PriceScaleMode.Logarithmic : PriceScaleMode.Normal },
    })
    const series = chart.addSeries(CandlestickSeries, {
      upColor: '#7cc36a', downColor: '#e5657a', wickUpColor: '#7cc36a', wickDownColor: '#e5657a', borderVisible: false,
    })
    const l = new DrawingLayer({
      chart,
      series,
      host: host.current!,
      bars: () => live.current.bars,
      tfSeconds: () => live.current.size,
      formatTime: (t) => new Date(t * 1000).toISOString().slice(0, 16).replace('T', ' '),
    })
    l.setStore(store)
    live.current.set = () =>
      series.setData(live.current.bars.map(([time, open, high, low, close]) => ({ time: time as UTCTimestamp, open, high, low, close })))
    panes.push({ chart, series, layer: l, live: live.current })
    setLayer(l)
    onLayer?.(l)
    return () => {
      l.destroy()
      chart.remove()
    }
  }, [])
  useEffect(() => {
    live.current.size = TF[tf]!
    live.current.bars = fold(BASE.slice(params.has('short') ? 6000 : 0), TF[tf]!)
    live.current.set()
  }, [tf])

  return (
    <div class="pane">
      <div class="host" ref={host} />
      {layer && <DrawStrip layer={layer} compact={phone} />}
    </div>
  )
}

function App() {
  const [tf, setTf] = useState('1h')
  const [layer, setLayer] = useState<DrawingLayer | null>(null)
  useEffect(() => {
    if (!layer) return
    const key = (e: KeyboardEvent) => layer.key(e) && e.preventDefault()
    addEventListener('keydown', key)
    return () => removeEventListener('keydown', key)
  }, [layer])
  return (
    <>
      <header>
        {Object.keys(TF).map((t) => (
          <button type="button" aria-pressed={t === tf} onClick={() => setTf(t)}>
            {t}
          </button>
        ))}
      </header>
      <main class={phone ? 'phone' : ''}>
        {layer && <DrawBar layer={layer} compact={phone} />}
        <div class="charts">
          <Pane tf={tf} onLayer={setLayer} />
          {params.has('two') && <Pane tf="4h" />}
        </div>
      </main>
    </>
  )
}
render(<App />, document.body)
Object.assign(window, { dev: { store, panes, BASE, parseDocText, saves: () => saves } })
