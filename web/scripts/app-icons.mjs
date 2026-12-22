// Renders public/icon.svg to the PNG sizes phones ask for. Needs Playwright, which is not a dependency.
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'

const { chromium } = createRequire(import.meta.url)('playwright')
const at = (path) => new URL(`../public/${path}`, import.meta.url)
const svg = readFileSync(at('icon.svg'), 'utf8')
const browser = await chromium.launch()
for (const size of [180, 192, 512]) {
  const page = await browser.newPage({ viewport: { width: size, height: size } })
  await page.setContent(`<style>body{margin:0}svg{display:block;width:${size}px;height:${size}px}</style>${svg}`)
  await page.screenshot({ path: at(`icon-${size}.png`).pathname })
}
await browser.close()
