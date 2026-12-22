// Browser checks for the drawing layer. Needs `npm run dev` running and Playwright available:
//   PLAYWRIGHT=/opt/node22/lib/node_modules/ node draw-dev/e2e.mjs [folder for screenshots]
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
const { chromium } = createRequire(process.env.PLAYWRIGHT ?? '/opt/node22/lib/node_modules/')('playwright')
const out = process.argv[2]
const URL = 'http://127.0.0.1:5391/'
const browser = await chromium.launch()
const errors = []
let done = 0
const step = async (name, fn) => {
  await fn()
  done++
  console.log('ok', name)
}
async function open(query, options) {
  const page = await (await browser.newContext(options)).newPage()
  page.on('pageerror', (e) => errors.push(e.message))
  page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
  await page.goto(URL + query)
  await page.waitForFunction(() => window.dev?.panes[0]?.live.bars.length > 0)
  await page.waitForTimeout(500)
  const s = {
    page,
    box: await page.locator('.host').first().boundingBox(),
    shot: (name) => (out ? page.screenshot({ path: `${out}/${name}.png` }) : null),
    settle: () => page.waitForTimeout(60),
    list: () => page.evaluate(() => dev.store.drawings),
    selected: () => page.evaluate(() => dev.panes[0].layer.selectedId.value),
    range: () => page.evaluate(() => dev.panes[0].chart.timeScale().getVisibleLogicalRange()),
    px: (p) => page.evaluate((q) => dev.panes[0].layer.toPixel(q), p),
    tool: (name) => page.getByRole('button', { name, exact: true }).first().click(),
    tf: (name) => page.getByRole('button', { name, exact: true }).click().then(() => page.waitForTimeout(150)),
  }
  s.at = (x, y) => [s.box.x + x, s.box.y + y]
  s.last = async () => (await s.list()).at(-1)
  return s
}

// Mouse
{
  const s = await open('?fresh', { viewport: { width: 1280, height: 800 } })
  const { page } = s
  const click = async (x, y) => {
    await page.mouse.move(...s.at(x, y))
    await page.mouse.down()
    await page.mouse.up()
    await s.settle()
  }
  const drag = async (a, b) => {
    await page.mouse.move(...s.at(...a))
    await page.mouse.down()
    await page.mouse.move(...s.at((a[0] + b[0]) / 2, (a[1] + b[1]) / 2), { steps: 4 })
    await page.mouse.move(...s.at(...b), { steps: 4 })
    await page.mouse.up()
    await s.settle()
  }
  const near = (a, b, by, what) => assert.ok(Math.abs(a - b) <= by, `${what}: ${a} is not within ${by} of ${b}`)

  await step('every tool places a drawing where it was clicked', async () => {
    const tools = [
      ['Trend line', [100, 120], [260, 60]],
      ['Ray', [100, 180], [200, 160]],
      ['Extended line', [300, 300], [420, 280]],
      ['Horizontal line', [500, 640]],
      ['Horizontal ray', [700, 600]],
      ['Vertical line', [60, 300]],
      ['Parallel channel', [320, 180], [470, 120], [470, 170]],
      ['Fib retracement', [520, 100], [680, 260]],
      ['Fib extension', [140, 500], [220, 420], [300, 480]],
      ['Long position', [760, 250]],
      ['Short position', [760, 450]],
      ['Measure', [520, 520], [620, 420]],
      ['Rectangle', [360, 420], [470, 530]],
      ['Arrow', [900, 560], [980, 500]],
    ]
    for (const [name, ...points] of tools) {
      const before = (await s.list()).length
      await s.tool(name)
      for (const p of points) await click(...p)
      const list = await s.list()
      assert.equal(list.length, before + 1, name)
      const p = await s.px(list.at(-1).points[0])
      near(p.x, points[0][0], 5, `${name} x`)
      near(p.y, points[0][1], 1, `${name} y`)
      assert.equal(await s.selected(), list.at(-1).id)
      await page.keyboard.press('Escape')
    }
  })
  await step('text opens its field and takes typing', async () => {
    await s.tool('Text')
    await click(980, 80)
    await page.waitForTimeout(100)
    await page.keyboard.type('Weekly high')
    await page.keyboard.press('Enter')
    assert.equal((await s.last()).text, 'Weekly high')
    await page.keyboard.press('Escape')
  })
  await step('brush draws a stroke and stays active', async () => {
    await s.tool('Brush')
    await page.mouse.move(...s.at(900, 150))
    await page.mouse.down()
    for (let i = 0; i <= 40; i++) await page.mouse.move(...s.at(900 + i * 3, 150 + 30 * Math.sin(i / 5)))
    await page.mouse.up()
    const d = await s.last()
    assert.equal(d.kind, 'brush')
    assert.ok(d.points.length > 5 && d.points.length < 41)
    assert.equal(await page.evaluate(() => dev.panes[0].layer.tool.value), 'brush')
    await page.keyboard.press('Escape')
  })
  await s.shot('desktop-all')
  await step('a line can be selected, moved, reshaped and undone', async () => {
    const [d] = await s.list()
    const range = await s.range()
    const a = await s.px(d.points[0])
    const b = await s.px(d.points[1])
    await drag([(a.x + b.x) / 2, (a.y + b.y) / 2], [(a.x + b.x) / 2 + 60, (a.y + b.y) / 2 + 40])
    const [m] = await s.list()
    near((await s.px(m.points[0])).x, a.x + 60, 5, 'moved x')
    near((await s.px(m.points[0])).y, a.y + 40, 1, 'moved y')
    assert.deepEqual(await s.range(), range, 'the chart must not pan')
    const c = await s.px(m.points[1])
    await drag([c.x, c.y], [c.x + 40, c.y - 20])
    const [n] = await s.list()
    assert.deepEqual(n.points[0], m.points[0])
    near((await s.px(n.points[1])).x, c.x + 40, 5, 'handle x')
    await s.shot('desktop-selected')
    await page.keyboard.press('Control+z')
    await page.keyboard.press('Control+z')
    assert.deepEqual((await s.list())[0], d)
    await page.keyboard.press('Control+Shift+z')
    assert.deepEqual((await s.list())[0], m)
    await page.keyboard.press('Control+z')
  })
  await step('escape in the middle of a drag puts it back', async () => {
    const [d] = await s.list()
    const a = await s.px(d.points[0])
    const b = await s.px(d.points[1])
    await page.mouse.move(...s.at((a.x + b.x) / 2, (a.y + b.y) / 2))
    await page.mouse.down()
    await page.mouse.move(...s.at(400, 400), { steps: 5 })
    await page.keyboard.press('Escape')
    await page.mouse.up()
    assert.deepEqual((await s.list())[0], d)
  })
  await step('strip: colour, line, duplicate, lock, hide, delete', async () => {
    const [d] = await s.list()
    await page.evaluate((id) => dev.panes[0].layer.select(id), d.id)
    await page.getByRole('button', { name: 'Colour', exact: true }).click()
    await page.getByRole('button', { name: 'Orange' }).click()
    await s.shot('desktop-colour')
    await page.keyboard.press('Escape')
    await page.getByRole('button', { name: /^Line: / }).click()
    await page.getByRole('button', { name: 'dashed' }).click()
    await page.getByRole('button', { name: '4 px' }).click()
    await page.keyboard.press('Escape')
    assert.deepEqual((await s.list())[0].style, { color: '#f08c4a', width: 4, line: 'dashed' })
    const count = (await s.list()).length
    await page.getByRole('button', { name: 'Duplicate' }).click()
    const copy = await s.last()
    assert.equal((await s.list()).length, count + 1)
    assert.equal(await s.selected(), copy.id)
    await page.getByRole('button', { name: 'Lock', exact: true }).click()
    const p = await s.px(copy.points[0])
    await drag([p.x, p.y], [p.x + 80, p.y + 80])
    await page.evaluate((id) => dev.panes[0].layer.select(id), copy.id)
    await page.keyboard.press('Delete')
    assert.deepEqual((await s.last()).points, copy.points, 'locked')
    await page.evaluate(() => dev.panes[0].chart.timeScale().scrollToRealTime())
    await page.waitForTimeout(1200)
    await page.getByRole('button', { name: 'Unlock', exact: true }).click()
    await page.getByRole('button', { name: 'Hide', exact: true }).click()
    assert.equal(await s.selected(), null)
    await page.getByRole('button', { name: 'Drawings on this symbol' }).click()
    await s.shot('desktop-list')
    await page.getByRole('button', { name: 'Show Trend line' }).first().click()
    await page.keyboard.press('Escape')
    await page.evaluate((id) => dev.panes[0].layer.select(id), copy.id)
    await page.keyboard.press('Delete')
    assert.equal((await s.list()).length, count)
  })
  await step('the magnet snaps to the high of a bar', async () => {
    const bar = await page.evaluate(() => dev.panes[0].live.bars.at(-30))
    const p = await s.px({ time: bar[0], price: bar[2] })
    await s.tool('Magnet')
    await s.tool('Horizontal ray')
    await click(p.x + 1, p.y - 9)
    assert.deepEqual((await s.last()).points[0], { time: bar[0], price: bar[2] })
    await s.tool('Magnet')
    await page.keyboard.press('Delete')
  })
  await step('panning and zooming still work, with and without a tool', async () => {
    const before = await s.range()
    await drag([560, 690], [700, 690])
    const after = await s.range()
    assert.ok(after.from < before.from - 5)
    await s.tool('Trend line')
    await page.mouse.move(...s.at(600, 300))
    await page.mouse.wheel(0, -300)
    await page.waitForTimeout(100)
    const zoomed = await s.range()
    assert.ok(zoomed.to - zoomed.from < after.to - after.from)
    await page.keyboard.press('Escape')
  })
  await step('points stay on their bar on every timeframe', async () => {
    const [d] = await s.list()
    for (const tf of ['15m', '4h', '1D', '1W', '1h']) {
      await s.tf(tf)
      const r = await page.evaluate((point) => {
        const { live, layer, chart } = dev.panes[0]
        const i = live.bars.findLastIndex((b) => b[0] <= point.time)
        return { x: layer.toPixel(point).x, want: chart.timeScale().timeToCoordinate(live.bars[i][0]), open: live.bars[i][0], size: live.size }
      }, d.points[0])
      near(r.x, r.want, 0.01, tf)
      assert.ok(d.points[0].time - r.open < r.size)
      if (tf === '4h') await s.shot('desktop-4h')
    }
  })
  await step('points can be placed in the future and before the first bar', async () => {
    await page.evaluate(() => dev.panes[0].chart.timeScale().setVisibleLogicalRange({ from: 2200, to: 2320 }))
    await s.settle()
    await s.tool('Trend line')
    await click(700, 300)
    await click(1100, 200)
    const f = await s.last()
    const end = await page.evaluate(() => dev.panes[0].live.bars.at(-1)[0])
    assert.ok(f.points[1].time > end + 3600 * 10 && (f.points[1].time - end) % 3600 === 0)
    await s.shot('desktop-future')
    await page.evaluate(() => dev.panes[0].chart.timeScale().setVisibleLogicalRange({ from: -60, to: 60 }))
    await s.settle()
    await s.tool('Rectangle')
    await click(200, 200)
    await click(400, 300)
    const p = await s.last()
    const start = await page.evaluate(() => dev.panes[0].live.bars[0][0])
    assert.ok(p.points[0].time < start && p.points[1].time < start)
    near((await s.px(p.points[0])).x, 200, 10, 'past x')
  })
  await step('a reload restores everything', async () => {
    const list = await s.list()
    await page.goto(URL)
    await page.waitForFunction(() => window.dev?.panes[0]?.live.bars.length > 0)
    assert.deepEqual(await s.list(), list)
    await page.context().close()
  })
}

// Speed with 200 drawings
{
  const s = await open('?fresh', { viewport: { width: 1280, height: 800 } })
  await step('200 drawings', async () => {
    const r = await s.page.evaluate(async () => {
      const { live, layer, chart, series } = dev.panes[0]
      const kinds = ['trend', 'ray', 'rect', 'fib', 'long', 'measure', 'channel', 'hline']
      const b = live.bars
      const drawings = Array.from({ length: 200 }, (_, i) => {
        const kind = kinds[i % kinds.length]
        const at = (k) => b[(b.length - 1 - ((i * 37) % 2000)) + k] ?? b.at(-1)
        const n = { hline: 1, long: 3, channel: 3 }[kind] ?? 2
        const points = [0, 20, 20].slice(0, n).map((k, j) => ({ time: at(k)[0], price: at(k)[1 + j] }))
        if (kind === 'long') { points[1].price = points[0].price + 400; points[2].price = points[0].price - 200 }
        return { id: `p${i}`, kind, points, style: { color: '#6fb1e0', width: 2, line: 'solid' }, text: '', locked: false, hidden: false }
      })
      const t0 = performance.now()
      dev.store.load({ version: 1, symbol: 'demo:BTC-USD', drawings })
      await new Promise((r) => setTimeout(r, 300))
      const paints = () => {
        const own = layer.refresh
        let ms = 0, n = 0, built = 0
        layer.refresh = function () { const k = this.frameKey; const t = performance.now(); own.call(this); ms += performance.now() - t; n++; if (k !== this.frameKey) built++ }
        return () => { delete layer.refresh; return { ms, n, built } }
      }
      let stop = paints()
      const seen = []
      for (let i = 0; i < 60; i++) {
        chart.timeScale().setVisibleLogicalRange({ from: 1000 + i * 4, to: 1400 + i * 4 })
        await new Promise(requestAnimationFrame)
        seen.push(layer.onScreen)
      }
      const pan = stop()
      stop = paints()
      // A live tick that does not move the scales must not rebuild anything.
      const last = b.at(-1)
      for (let i = 0; i < 30; i++) {
        series.update({ time: last[0], open: last[1], high: last[2], low: last[3], close: last[4] - (i % 2) })
        await new Promise(requestAnimationFrame)
      }
      const tick = stop()
      return { pan, tick, most: Math.max(...seen), least: Math.min(...seen), saves: dev.saves() }
    })
    console.log(JSON.stringify(r))
    assert.ok(r.pan.ms / r.pan.built < 8, 'rebuild per frame')
    assert.ok(r.most < 200, 'culling')
    assert.equal(r.tick.built, 0, 'no work without change')
    assert.equal(r.saves, 0, 'loading must not save')
    await s.shot('desktop-200')
    await s.page.context().close()
  })
}

// Log scale, and history that arrives later
{
  const s = await open('?fresh&short&log', { viewport: { width: 1280, height: 800 } })
  await step('on a log scale a moved drawing keeps its shape', async () => {
    await s.tool('Trend line')
    await s.page.mouse.click(...s.at(300, 200))
    await s.page.mouse.click(...s.at(500, 400))
    await s.settle()
    await s.page.mouse.move(...s.at(400, 300))
    await s.page.mouse.down()
    await s.page.mouse.move(...s.at(480, 450), { steps: 5 })
    await s.page.mouse.up()
    const [a, b] = await Promise.all((await s.last()).points.map((p) => s.px(p)))
    assert.ok(Math.abs(b.y - a.y - 200) < 0.5 && Math.abs(a.y - 350) < 1.5, JSON.stringify([a, b]))
  })
  await step('older history and new bars leave drawings where they are', async () => {
    const same = await s.page.evaluate(async () => {
      const { live, layer, chart, series } = dev.panes[0]
      const first = live.bars[0][0]
      const old = { time: first - 7200 * 3, price: 60000 }
      const kept = dev.store.drawings[0].points[0]
      const gap = () => layer.toPixel(kept).x - layer.toPixel(old).x
      const before = gap()
      const older = Array.from({ length: 300 }, (_, i) => [first - (300 - i) * 3600, 60000, 60100, 59900, 60050, 1])
      live.bars = [...older, ...live.bars]
      // The bars are known but not on the chart yet: nothing may jump, even for one frame.
      const early = layer.toPixel(kept).x
      const shown = chart.timeScale().timeToCoordinate(live.bars.findLast((b) => b[0] <= kept.time)[0])
      live.set()
      await new Promise((r) => setTimeout(r, 100))
      return { drift: gap() - before, lag: early - shown }
    })
    assert.ok(Math.abs(same.drift) < 0.01 && Math.abs(same.lag) < 0.01, JSON.stringify(same))
    await s.page.context().close()
  })
}

// Two charts share one store
{
  const s = await open('?fresh&two', { viewport: { width: 2560, height: 1440 } })
  await step('two charts of one symbol show the same drawings', async () => {
    await s.tool('Fib retracement')
    await s.page.mouse.click(...s.at(500, 300))
    await s.page.mouse.click(...s.at(800, 700))
    await s.tool('Long position')
    await s.page.mouse.click(...s.at(900, 500))
    await s.settle()
    assert.deepEqual(await s.page.evaluate(() => dev.panes.map((p) => p.layer.onScreen)), [2, 2])
    await s.shot('desktop-two')
    await s.page.context().close()
  })
}

// Touch
{
  const s = await open('?fresh', {
    viewport: { width: 390, height: 844 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true,
  })
  const { page } = s
  const cdp = await page.context().newCDPSession(page)
  const send = (type, ...pts) =>
    cdp.send('Input.dispatchTouchEvent', { type, touchPoints: pts.map(([x, y], id) => ({ x: s.box.x + x, y: s.box.y + y, id })) })
  const slide = async (a, b, { hold = 0, end = 80, steps = 8 } = {}) => {
    await send('touchStart', a)
    if (hold) await page.waitForTimeout(hold)
    for (let i = 1; i <= steps; i++) {
      await send('touchMove', [a[0] + ((b[0] - a[0]) * i) / steps, a[1] + ((b[1] - a[1]) * i) / steps])
      await page.waitForTimeout(12)
    }
    await page.waitForTimeout(end)
    await send('touchEnd')
    await s.settle()
  }
  const tap = async (x, y) => {
    await send('touchStart', [x, y])
    await page.waitForTimeout(40)
    await send('touchEnd')
    await s.settle()
  }
  const pick = async (name) => {
    await page.getByRole('button', { name: /^Drawing tool/ }).click()
    await page.waitForTimeout(100)
    if (name === 'Trend line') await s.shot('phone-tools')
    await page.getByRole('button', { name, exact: true }).click()
    await s.settle()
  }
  const near = (a, b, by, what) => assert.ok(Math.abs(a - b) <= by, `${what}: ${a} is not within ${by} of ${b}`)

  await step('phone: one finger pans, two fingers zoom', async () => {
    const a = await s.range()
    await slide([100, 400], [250, 400])
    await page.waitForTimeout(900)
    const b = await s.range()
    assert.ok(b.from < a.from - 3)
    await pinch()
    const c = await s.range()
    assert.ok(c.to - c.from < (b.to - b.from) * 0.8, 'zoomed')
    await page.evaluate(() => dev.panes[0].chart.timeScale().applyOptions({ barSpacing: 6 }))
    await s.settle()
  })
  async function pinch() {
    await send('touchStart', [170, 300])
    await send('touchStart', [170, 300], [210, 300])
    for (let i = 1; i <= 10; i++) await send('touchMove', [170 - i * 8, 300], [210 + i * 8, 300])
    await send('touchEnd')
    await page.waitForTimeout(200)
  }
  await step('phone: the point lands above the finger, a tap lands under it', async () => {
    const before = await s.range()
    await pick('Trend line')
    await send('touchStart', [80, 400])
    for (let i = 1; i <= 8; i++) await send('touchMove', [80 + i * 5, 400 + i * 3])
    await page.waitForTimeout(80)
    await s.shot('phone-reticle')
    await send('touchEnd')
    await tap(290, 250)
    const d = await s.last()
    const [p, q] = [await s.px(d.points[0]), await s.px(d.points[1])]
    near(p.x, 120, 8, 'x')
    near(p.y, 424 - 64, 1, 'y')
    near(q.x, 290, 8, 'tap x')
    near(q.y, 250, 1, 'tap y')
    assert.deepEqual(await s.range(), before, 'the chart must not pan')
    await s.shot('phone-selected')
  })
  await step('phone: a pinch zooms even while a tool is active', async () => {
    await pick('Rectangle')
    const a = await s.range()
    const n = (await s.list()).length
    await pinch()
    const b = await s.range()
    assert.ok(b.to - b.from < (a.to - a.from) * 0.8, 'zoomed')
    assert.equal((await s.list()).length, n)
    assert.equal(await page.evaluate(() => dev.panes[0].layer.placed.value), 0)
    await page.evaluate(() => dev.panes[0].layer.pickTool(null))
  })
  await step('phone: handles answer 22 px away; an unselected drawing does not stop a pan', async () => {
    await page.evaluate(() => dev.panes[0].chart.timeScale().applyOptions({ barSpacing: 6 }))
    await page.evaluate(() => dev.store.clear())
    await pick('Trend line')
    await tap(120, 420)
    await tap(280, 300)
    let d = await s.last()
    const p = await s.px(d.points[1])
    await slide([p.x + 20, p.y + 20], [p.x + 20, p.y + 80])
    d = await s.last()
    const q = await s.px(d.points[1])
    near(q.y, p.y + 60 - 48, 2, 'raised handle')
    await tap(60, 100)
    assert.equal(await s.selected(), null)
    const [a, b] = [await s.px(d.points[0]), await s.px(d.points[1])]
    const mid = [(a.x + b.x) / 2, (a.y + b.y) / 2]
    const range = await s.range()
    await slide(mid, [mid[0] + 80, mid[1]])
    await page.waitForTimeout(900)
    assert.ok((await s.range()).from < range.from - 3, 'panned')
    assert.deepEqual(await s.last(), d)
    const m = await s.px(d.points[0])
    const m2 = await s.px(d.points[1])
    await tap((m.x + m2.x) / 2, (m.y + m2.y) / 2 + 15)
    assert.equal(await s.selected(), d.id)
  })
  await step('phone: buttons are 44 px', async () => {
    for (const b of await page.locator('.draw-bar button:visible, .draw-strip button:visible').all()) {
      const r = await b.boundingBox()
      assert.ok(r.width >= 44 && r.height >= 44, JSON.stringify(r))
    }
    const strip = await page.locator('.draw-strip').boundingBox()
    assert.ok(strip.x >= 0 && strip.x + strip.width <= 390)
    await page.evaluate(() => dev.store.clear())
    for (const [name, x, y] of [['Long position', 90, 420], ['Text', 60, 160]]) {
      await pick(name)
      await tap(x, y)
      await page.waitForTimeout(150)
      await s.shot(`phone-${name.split(' ')[0].toLowerCase()}`)
      await page.keyboard.press('Escape')
    }
  })
}

await browser.close()
assert.deepEqual(errors, [])
console.log(`${done} checks passed`)
