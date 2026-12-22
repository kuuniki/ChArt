// Every tool through its whole life on a phone and on a large screen, plus cases that once broke.
// Needs `npm run dev`: PLAYWRIGHT=/opt/node22/lib/node_modules/ node draw-dev/regress.mjs [screenshot folder]
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
const { chromium } = createRequire(process.env.PLAYWRIGHT ?? '/opt/node22/lib/node_modules/')('playwright')
const out = process.argv[2]
const URL = 'http://127.0.0.1:5391/'
const browser = await chromium.launch()
const errors = []
const failed = []
const step = async (name, fn) => {
  try {
    await fn()
    console.log('ok  ', name)
  } catch (e) {
    failed.push(name)
    console.log('FAIL', name, '\n    ', String(e.message).split('\n').slice(0, 6).join('\n     '))
  }
}
const near = (a, b, by, what) => assert.ok(Math.abs(a - b) <= by, `${what}: ${a} is not within ${by} of ${b}`)
const TOOLS = [
  ['Trend line', [60, 420], [200, 330]],
  ['Ray', [60, 420], [200, 330]],
  ['Extended line', [100, 420], [200, 330]],
  ['Horizontal line', [150, 380]],
  ['Horizontal ray', [150, 380]],
  ['Vertical line', [150, 380]],
  ['Parallel channel', [60, 420], [200, 330], [200, 420]],
  ['Rectangle', [60, 420], [200, 330]],
  ['Fib retracement', [60, 460], [200, 300]],
  ['Fib extension', [60, 460], [140, 380], [220, 430]],
  ['Long position', [100, 380]],
  ['Short position', [100, 380]],
  ['Measure', [60, 420], [200, 330]],
  ['Text', [100, 380]],
  ['Arrow', [60, 420], [200, 330]],
  ['Brush', [60, 420], [200, 330]],
]

async function open(query, options) {
  const context = await browser.newContext({ colorScheme: 'dark', ...options })
  const page = await context.newPage()
  page.on('pageerror', (e) => errors.push(e.message))
  page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
  const ready = async () => {
    await page.waitForFunction(() => window.dev?.panes[0]?.live.bars.length > 0)
    await page.waitForTimeout(400)
  }
  await page.goto(URL + query)
  await ready()
  const box = await page.locator('.host').first().boundingBox()
  const cdp = await context.newCDPSession(page)
  const wait = (ms = 60) => page.waitForTimeout(ms)
  const s = {
    page, box, wait,
    shot: (name) => (out ? page.screenshot({ path: `${out}/${name}.png` }) : null),
    at: (x, y) => [box.x + x, box.y + y],
    list: () => page.evaluate(() => dev.store.drawings),
    last: () => page.evaluate(() => dev.store.drawings.at(-1)),
    selected: () => page.evaluate(() => dev.panes[0].layer.selectedId.value),
    range: () => page.evaluate(() => dev.panes[0].chart.timeScale().getVisibleLogicalRange()),
    px: (p) => page.evaluate((q) => dev.panes[0].layer.toPixel(q), p),
    clear: () => page.evaluate(() => (dev.panes[0].layer.select(null), dev.store.clear())),
    select: (id) => page.evaluate((q) => dev.panes[0].layer.select(q), id),
    tf: async (name) => {
      await page.getByRole('button', { name, exact: true }).click()
      await wait(120)
    },
    reload: async () => {
      await page.goto(URL)
      await ready()
    },
    touch: (type, ...pts) =>
      cdp.send('Input.dispatchTouchEvent', { type, touchPoints: pts.map(([x, y, id], i) => ({ x: box.x + x, y: box.y + y, id: id ?? i })) }),
    tap: async (x, y) => {
      await s.touch('touchStart', [x, y])
      await wait(40)
      await s.touch('touchEnd')
      await wait()
    },
    slide: async (a, b, steps = 8) => {
      await s.touch('touchStart', a)
      for (let i = 1; i <= steps; i++) {
        await s.touch('touchMove', [a[0] + ((b[0] - a[0]) * i) / steps, a[1] + ((b[1] - a[1]) * i) / steps])
        await wait(12)
      }
      await wait(80)
      await s.touch('touchEnd')
      await wait()
    },
    click: async (x, y) => {
      await page.mouse.move(...s.at(x, y))
      await page.mouse.down()
      await wait(20)
      await page.mouse.up()
      await wait()
    },
    drag: async (a, b, steps = 6) => {
      await page.mouse.move(...s.at(...a))
      await page.mouse.down()
      for (let i = 1; i <= steps; i++) await page.mouse.move(...s.at(a[0] + ((b[0] - a[0]) * i) / steps, a[1] + ((b[1] - a[1]) * i) / steps))
      await page.mouse.up()
      await wait()
    },
    button: (name) => page.getByRole('button', { name, exact: true }).first().click(),
  }
  return s
}

/** Creates, selects, moves, reshapes, restyles, undoes, reloads and changes timeframe. */
async function life(s, phone, [name, ...points]) {
  const { page } = s
  const press = phone ? s.tap : s.click
  const pull = phone ? s.slide : s.drag
  await s.clear()
  await s.wait()
  if (phone) await page.getByRole('button', { name: /^Drawing tool/ }).click()
  await s.button(name)
  await s.wait()
  const range = await s.range()
  if (name === 'Brush') {
    await pull(points[0], points[1])
    await page.evaluate(() => dev.panes[0].layer.pickTool(null))
  } else for (const p of points) await press(...p)
  await s.wait(name === 'Text' ? 200 : 60)
  let d = await s.last()
  assert.ok(d, 'created')
  if (name === 'Text') {
    await page.keyboard.type('Weekly high')
    await page.keyboard.press('Enter')
    d = await s.last()
    assert.equal(d.text, 'Weekly high')
  }
  const first = await s.px(d.points[0])
  near(first.x, points[0][0], 8, 'x')
  near(first.y, points[0][1], 1, 'y')
  await s.shot(`${phone ? 'phone' : 'wide'}-${name.replaceAll(' ', '-')}`)

  // Deselect far away, then select by touching the shape itself.
  await press(330, 60)
  assert.equal(await s.selected(), null, 'deselected')
  const second = d.points[1] && !/position/.test(name) ? await s.px(d.points[1]) : null
  const grab =
    name === 'Rectangle' ? [first.x, (first.y + second.y) / 2]
    : name === 'Fib retracement' ? [(first.x + second.x) / 2, first.y]
    : name === 'Fib extension' ? [(first.x + second.x) / 2, (first.y + second.y) / 2]
    : name === 'Horizontal line' ? [first.x + 40, first.y]
    : name === 'Horizontal ray' ? [first.x + 60, first.y]
    : name === 'Vertical line' ? [first.x, first.y + 90]
    : /position/.test(name) ? [first.x + 40, first.y]
    : name === 'Text' ? [first.x + 20, first.y]
    : name === 'Measure' ? [(first.x + second.x) / 2 - 30, (first.y + second.y) / 2]
    : [(first.x + second.x) / 2 - 25, (first.y + second.y) / 2 + (25 * (first.y - second.y)) / (second.x - first.x)]
  await press(...grab)
  assert.equal(await s.selected(), d.id, 'selected by its shape')
  assert.deepEqual((await s.last()).points, d.points, 'selecting must not move it')

  await pull(grab, [grab[0] + 48, grab[1] - 40])
  let m = await s.last()
  const moved = await s.px(m.points[0])
  near(moved.x, first.x + 48, 8, 'moved x')
  near(moved.y, first.y - 40, 1.5, 'moved y')
  assert.deepEqual(await s.range(), range, 'must not pan')
  assert.equal(await page.evaluate(() => dev.panes[0].layer.gesture), null, 'no gesture left')

  const handles = await page.evaluate(() => dev.panes[0].layer.frame.handles)
  for (const [i, h] of handles.entries()) {
    const now = (await page.evaluate(() => dev.panes[0].layer.frame.handles))[i]
    await pull([now.x, now.y], [now.x + 24, now.y + 60])
    assert.notDeepEqual((await s.last()).points, m.points, `handle ${i}`)
    assert.equal(await s.selected(), d.id)
    await page.evaluate(() => dev.panes[0].layer.undo())
    assert.deepEqual((await s.last()).points, m.points, `undo handle ${i}`)
    void h
  }
  await s.button('Colour')
  await page.getByRole('button', { name: 'Orange' }).click()
  await page.keyboard.press('Escape')
  await s.wait()
  assert.equal((await s.last()).style.color, '#f08c4a')
  await s.button('Undo')
  assert.equal((await s.last()).style.color, m.style.color)
  await s.button('Undo')
  assert.deepEqual((await s.last()).points, d.points)
  await s.button('Redo')
  assert.deepEqual((await s.last()).points, m.points)

  await s.reload()
  assert.deepEqual(await s.last(), m, 'reload')
  const spots = []
  for (const tf of ['15m', '4h', '1D', '1W', '1h']) {
    await s.tf(tf)
    const r = await page.evaluate((points) => {
      const { live, layer, chart } = dev.panes[0]
      return points.map((p) => {
        const end = live.bars.at(-1)[0]
        const i = live.bars.findLastIndex((b) => b[0] <= p.time)
        return { x: layer.toPixel(p).x, want: p.time <= end ? chart.timeScale().timeToCoordinate(live.bars[i][0]) : null }
      })
    }, m.points)
    for (const p of r) if (p.want !== null) near(p.x, p.want, 0.01, `${tf} x`)
    assert.ok(name === 'Brush' || (await page.evaluate(() => dev.panes[0].layer.onScreen)) >= 0)
    spots.push(r)
  }
  assert.deepEqual(await s.last(), m, 'timeframes must not change it')
  await s.wait()
}

for (const phone of [true, false]) {
  const s = await open(
    '?fresh',
    phone ? { viewport: { width: 390, height: 844 }, deviceScaleFactor: 3, isMobile: true, hasTouch: true } : { viewport: { width: 2560, height: 1440 } },
  )
  for (const t of TOOLS) await step(`${phone ? '390x844 touch' : '2560x1440 mouse'}: ${t[0]}`, () => life(s, phone, t))
  await s.page.context().close()
}

const wide = await open('?fresh', { viewport: { width: 2560, height: 1440 } })
{
  const s = wide
  const { page } = s
  const draw = async (name, ...pts) => {
    await s.button(name)
    for (const p of pts) await s.click(...p)
    return s.last()
  }
  await step('a line inside a selected rectangle can be clicked', async () => {
    const t = await draw('Trend line', [400, 500], [600, 420])
    const r = await draw('Rectangle', [300, 600], [800, 300])
    assert.equal(await s.selected(), r.id)
    await s.click(500, 460)
    assert.equal(await s.selected(), t.id)
    assert.deepEqual((await s.last()).points, r.points)
  })
  await step('a slow or shaky click places one point, not a tiny line', async () => {
    await s.clear()
    await s.button('Trend line')
    await page.mouse.move(...s.at(500, 500))
    await page.mouse.down()
    await page.mouse.move(...s.at(505, 504), { steps: 3 })
    await page.mouse.up()
    await s.wait()
    assert.equal((await s.list()).length, 0)
    await page.keyboard.press('Escape')
    await page.keyboard.press('Escape')
    await s.button('Trend line')
    await s.drag([500, 500], [700, 400])
    assert.equal((await s.list()).length, 1, 'press, drag and release still works')
  })
  await step('a slow click on Text leaves its field open', async () => {
    await s.clear()
    await s.button('Text')
    await page.mouse.move(...s.at(600, 300))
    await page.mouse.down()
    await s.wait(200)
    await page.mouse.up()
    await s.wait(100)
    await page.keyboard.type('Slow')
    assert.equal((await s.last()).text, 'Slow')
  })
  await step('the text field stays closed when the text is selected again', async () => {
    const d = await s.last()
    await s.click(1200, 900)
    await s.wait(200)
    assert.equal(await s.selected(), null)
    await s.click(610, 300)
    await s.wait(200)
    assert.equal(await s.selected(), d.id)
    assert.equal(await page.locator('.draw-pop:popover-open').count(), 0)
  })
  await step('a drag whose release was lost ends on the next move', async () => {
    await s.clear()
    const d = await draw('Horizontal line', [500, 500])
    await page.mouse.move(...s.at(700, 500))
    await page.mouse.down()
    await page.mouse.move(...s.at(700, 540), { steps: 3 })
    const y = (await s.px((await s.last()).points[0])).y
    await page.evaluate(([x, cy]) => {
      const o = { pointerId: 1, pointerType: 'mouse', buttons: 0, button: -1, clientX: x, clientY: cy, bubbles: true }
      document.querySelector('.host canvas').dispatchEvent(new PointerEvent('pointermove', o))
    }, s.at(700, 700))
    await s.wait()
    assert.equal(await page.evaluate(() => dev.panes[0].layer.gesture), null)
    near((await s.px((await s.last()).points[0])).y, y, 1, 'stays where it was let go')
    await page.mouse.up()
    void d
  })
  await step('hiding everything also deselects', async () => {
    await s.clear()
    const d = await draw('Trend line', [400, 500], [600, 420])
    assert.equal(await s.selected(), d.id)
    await page.evaluate(() => dev.store.updateAll({ hidden: true }))
    assert.equal(await s.selected(), null)
    await page.keyboard.press('Delete')
    assert.equal((await s.list()).length, 1)
  })
  await step('changing only the price on 4h keeps the 1h time', async () => {
    await s.clear()
    // 02:00, inside a 4h bar.
    const time = await page.evaluate(() => dev.panes[0].live.bars.findLast((b) => b[0] % 14400 === 7200 && b[0] < dev.panes[0].live.bars.at(-60)[0])[0])
    const p = await s.px({ time, price: 64000 })
    const d = await draw('Trend line', [p.x, 700], [p.x + 100, 500])
    assert.equal(d.points[0].time, time)
    await s.tf('4h')
    const q = await s.px(d.points[0])
    await s.drag([q.x, q.y], [q.x, q.y - 60])
    const m = await s.last()
    assert.notEqual(m.points[0].price, d.points[0].price)
    assert.equal(m.points[0].time, time)
    await s.tf('1h')
  })
  await step('horizontal edges of a rectangle are sharp', async () => {
    await s.clear()
    const d = await draw('Rectangle', [300, 500.4], [700, 300.4])
    await page.evaluate((id) => dev.store.update(id, { style: { color: '#ffffff', width: 1, line: 'solid' } }), d.id)
    await s.select(null)
    await s.wait(100)
    const y = (await s.px(d.points[0])).y
    const column = await page.evaluate(({ x, y }) => {
      const c = [...document.querySelectorAll('.host canvas')].filter((e) => e.clientWidth > 300 && e.clientHeight > 300)[0]
      const data = c.getContext('2d').getImageData(x, Math.round(y) - 4, 1, 9).data
      return Array.from({ length: 9 }, (_, i) => data[i * 4])
    }, { x: 331, y })
    assert.equal(column.filter((v) => v > 120).length, 1, column.join())
    assert.ok(Math.max(...column) > 245, column.join())
  })
}

// Leaks
await step('nothing listens or draws after the chart is gone', async () => {
  const { page } = wide
  const r = await page.evaluate(async () => {
    const live = new Set()
    const add = EventTarget.prototype.addEventListener
    const del = EventTarget.prototype.removeEventListener
    const key = (t, type, fn, o) => (t === window ? `${type}` : null)
    EventTarget.prototype.addEventListener = function (type, fn, o) { if (this === window || this === globalThis) live.add(fn); return add.call(this, type, fn, o) }
    EventTarget.prototype.removeEventListener = function (type, fn, o) { live.delete(fn); return del.call(this, type, fn, o) }
    void key
    const { layer, chart, series } = dev.panes[0]
    const Layer = layer.constructor
    const before = dev.store.listeners.size
    const other = new Layer({ ...layer.o })
    other.setStore(dev.store)
    const during = [live.size, dev.store.listeners.size - before]
    other.pickTool('trend')
    other.destroy()
    const views = series.panes
    void views, chart
    EventTarget.prototype.addEventListener = add
    EventTarget.prototype.removeEventListener = del
    return { during, after: [live.size, dev.store.listeners.size - before] }
  })
  assert.deepEqual(r, { during: [3, 1], after: [0, 0] })
})
await wide.page.context().close()

// Pen, palm and strokes that leave the chart
{
  const s = await open('?fresh', { viewport: { width: 390, height: 844 }, deviceScaleFactor: 3, isMobile: true, hasTouch: true })
  const { page } = s
  const fire = (type, pointerType, id, x, y, buttons = 1) =>
    page.evaluate(([type, pointerType, id, x, y, buttons]) => {
      const c = [...document.querySelectorAll('.host canvas')].filter((e) => e.clientWidth > 200 && e.clientHeight > 200).at(-1)
      c.dispatchEvent(new PointerEvent(type, { pointerId: id, pointerType, clientX: x, clientY: y, buttons, button: type === 'pointermove' ? -1 : 0, bubbles: true }))
    }, [type, pointerType, id, ...s.at(x, y), buttons])
  await step('a palm on the glass does not break a pen stroke', async () => {
    await page.evaluate(() => dev.panes[0].layer.pickTool('brush'))
    await fire('pointerdown', 'pen', 7, 60, 300)
    for (let i = 1; i < 6; i++) await fire('pointermove', 'pen', 7, 60 + i * 10, 300 + (i % 2) * 20)
    await fire('pointerdown', 'touch', 8, 200, 600)
    await fire('pointermove', 'touch', 8, 210, 610)
    for (let i = 6; i < 12; i++) await fire('pointermove', 'pen', 7, 60 + i * 10, 300 + (i % 2) * 20)
    await fire('pointerup', 'touch', 8, 210, 610, 0)
    await fire('pointerup', 'pen', 7, 170, 300, 0)
    const list = await s.list()
    assert.equal(list.length, 1)
    const ends = [await s.px(list[0].points[0]), await s.px(list[0].points.at(-1))]
    near(ends[0].x, 60, 1, 'start')
    near(ends[1].x, 170, 1, 'end')
    assert.equal(await page.evaluate(() => dev.panes[0].layer.fingers.size), 0)
    await page.evaluate(() => dev.panes[0].layer.pickTool(null))
  })
  await step('a second finger during a drag puts the drawing back and zooms', async () => {
    await s.clear()
    await page.evaluate(() => dev.panes[0].layer.pickTool('trend'))
    await s.tap(80, 500)
    await s.tap(220, 400)
    const d = await s.last()
    const a = await s.range()
    await s.touch('touchStart', [150, 450])
    await s.touch('touchMove', [170, 480])
    await s.touch('touchStart', [170, 480], [210, 480])
    for (let i = 1; i <= 8; i++) await s.touch('touchMove', [170 - i * 8, 480], [210 + i * 8, 480])
    await s.touch('touchEnd')
    await s.wait(200)
    assert.deepEqual(await s.last(), d)
    const b = await s.range()
    assert.ok(b.to - b.from < (a.to - a.from) * 0.8)
    // And the next single finger pans again.
    await s.tap(330, 60)
    const c = await s.range()
    await s.slide([100, 200], [200, 200])
    await s.wait(900)
    assert.ok((await s.range()).from < c.from - 1)
  })
  await page.context().close()
}

await browser.close()
if (errors.length) console.log('page errors', errors)
console.log(failed.length ? `${failed.length} failed` : 'all passed')
process.exit(failed.length || errors.length ? 1 : 0)
