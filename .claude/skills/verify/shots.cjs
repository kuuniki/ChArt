// node shots.cjs <address> <folder>: pictures of the main screens, plus console errors.
const { chromium } = require('playwright')
const { mkdirSync } = require('node:fs')

const [, , address = 'http://127.0.0.1:8096', folder = 'shots'] = process.argv
// A narrow window on a computer gets the phone's screens, with the tools in the top row.
const SIZES = [
  ['phone', 402, 874, true],
  ['phone-small', 390, 844, true],
  ['window', 694, 824, false],
  ['laptop', 1280, 800, false],
  ['monitor', 2560, 1440, false],
]

/** A finger held on the chart, which leaves the crosshair and its buttons behind. */
async function press(page) {
  const box = await page.locator('.phone-chart .canvas').boundingBox()
  const cdp = await page.context().newCDPSession(page)
  const touchPoints = [{ x: box.x + box.width * 0.4, y: box.y + box.height * 0.35 }]
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints })
  await page.waitForTimeout(700)
  await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
  await page.waitForTimeout(400)
}

async function phone(page, shot) {
  await page.waitForSelector('.phone-chart canvas')
  await page.waitForTimeout(1500)
  await shot('chart')
  // The narrow window has a mouse, not a finger.
  if (await page.evaluate(() => navigator.maxTouchPoints > 0)) {
    await press(page)
    await shot('held')
    await page.tap('.phone-chart .canvas', { position: { x: 80, y: 120 } })
  }
  await page.click('.tf-more, .tf-pick')
  await page.waitForTimeout(400)
  await shot('timeframes')
  await page.keyboard.press('Escape')
  await page.click('.symbol')
  await page.keyboard.type('eth')
  await page.waitForTimeout(700)
  await shot('search')
  await page.keyboard.press('Escape')
  for (const name of ['Watchlist', 'Layouts', 'Settings']) {
    await page.click(`.bottom-nav button:has-text("${name}")`)
    await page.waitForTimeout(400)
    await shot(name.toLowerCase())
  }
}

async function desktop(page, shot) {
  await page.waitForSelector('.grid canvas')
  await page.waitForTimeout(1500)
  await shot('one')
  for (const count of [4, 16]) {
    await page.click('.grid-button')
    await page.click(`[role=radio][aria-label="${count} charts"]`)
    await page.mouse.move(5, 500)
    await page.waitForTimeout(1500)
    await shot(String(count))
  }
  await page.click('[aria-label=Settings]')
  await page.waitForTimeout(400)
  await shot('settings')
}

;(async () => {
  mkdirSync(folder, { recursive: true })
  const browser = await chromium.launch()
  for (const [name, width, height, touch] of SIZES) {
    const context = await browser.newContext({
      viewport: { width, height },
      colorScheme: 'dark',
      isMobile: touch,
      hasTouch: touch,
      deviceScaleFactor: width <= 760 ? 2 : 1,
      serviceWorkers: 'block',
    })
    const page = await context.newPage()
    const errors = []
    page.on('console', (m) => m.type() === 'error' && errors.push(m.text()))
    page.on('pageerror', (e) => errors.push(String(e)))
    await page.goto(address)
    await (width <= 760 ? phone : desktop)(page, (part) => page.screenshot({ path: `${folder}/${name}-${part}.png` }))
    console.log(name, errors.length ? errors : 'no console errors')
    await context.close()
  }
  await browser.close()
})()
