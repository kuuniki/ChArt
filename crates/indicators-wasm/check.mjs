// Checks that the WASM build gives the same bits as the native build, live and in bulk, and times
// 16 charts x 10 indicators x 5000 bars.
// Usage: ./build.sh && cargo build --release -p wickline-indicators --examples
//        node check.mjs bars.csv TF_SECS     (lines t,o,h,l,c,v)
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { Indicator, initSync, registry } from './pkg/indicators.js'

const here = new URL('.', import.meta.url)
initSync({ module: readFileSync(new URL('pkg/indicators_bg.wasm', here)) })
const [, , csv, tf] = process.argv
const input = readFileSync(csv)
const rows = input.toString().trim().split('\n').map((r) => r.split(',').map(Number))
const cols = [0, 1, 2, 3, 4, 5].map((k) => Float64Array.from(rows, (r) => r[k]))
const n = rows.length
const { indicators } = JSON.parse(registry())
let bad = 0

for (const meta of indicators) {
  const native = execFileSync(new URL('../../target/release/examples/dump', here).pathname, [meta.id, '{}', tf], { input, maxBuffer: 1 << 28 })
    .toString().trim().split('\n').map((r) => r.split(',').map(Number))
  const outputs = meta.outputs.length
  const all = new Indicator(meta.id, '{}', Number(tf)).compute(...cols)
  // Load all but 200 bars, then feed the rest live with a wrong revision before each final one.
  const live = new Indicator(meta.id, '{}', Number(tf))
  live.compute(...cols.map((c) => c.subarray(0, n - 200)))
  let same = true
  for (let i = 0; i < n; i++) {
    for (let k = 0; k < outputs; k++) same &&= Object.is(all[k * n + i], native[i][k])
    if (i >= n - 200) {
      const [t, o, h, l, c, v] = rows[i]
      live.update(t, c, h * 1.1, l * 0.9, h, v * 3)
      const now = live.update(t, o, h, l, c, v)
      for (let k = 0; k < outputs; k++) same &&= Object.is(now[k], native[i][k])
    }
  }
  if (live.update(rows[0][0], 1, 1, 1, 1, 1) !== undefined) same = false
  if (!same) bad++, console.log(`${meta.id} DIFFERS`)
}
console.log(`${indicators.length} indicators, ${n} bars, ${bad} differ from native`)

for (const s of ['{"length":0}', '{"nope":1}', 'x']) {
  try {
    new Indicator('sma', s, 60)
    bad++
  } catch (e) {
    console.log(`rejects ${s}: ${e.message}`)
  }
}

const ids = ['ema', 'sma', 'bb', 'supertrend', 'vwap', 'ichimoku', 'rsi', 'macd', 'stochrsi', 'adx']
const five = cols.map((c, k) => Float64Array.from({ length: 5000 }, (_, i) => (k ? c[i % n] : i * Number(tf))))
const set = Array.from({ length: 16 }, () => ids).flat()
  .map((id) => new Indicator(id, id === 'sma' ? '{"length":200}' : '{}', Number(tf)))
let t0 = performance.now()
for (const i of set) i.compute(...five)
console.log(`load 160 indicators x 5000 bars: ${(performance.now() - t0).toFixed(1)} ms`)
const last = five.map((c) => c[4999])
t0 = performance.now()
for (let k = 0; k < 2000; k++) for (const i of set) i.update(last[0], last[1], last[2], last[3], last[4] + (k % 7), last[5])
console.log(`one tick on all 160: ${((performance.now() - t0) / 2).toFixed(1)} µs`)
process.exit(bad ? 1 : 0)
