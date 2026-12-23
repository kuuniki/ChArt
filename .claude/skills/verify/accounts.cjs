// Walks through accounts with made-up people and passkeys: node accounts.cjs <http://localhost:port> <folder> <phone|desktop>
// The server needs WICKIT_AUTH=tailscale and an empty data folder. Stops at the first step that does not work.
const { mkdirSync } = require('node:fs')
const { join } = require('node:path')
const { chromium } = require('playwright')

const [url, folder, kind = 'phone'] = process.argv.slice(2)
if (!url || !folder) throw new Error('usage: node accounts.cjs <http://localhost:port> <folder> <phone|desktop>')
const phone = kind === 'phone'
mkdirSync(folder, { recursive: true })
const shape = phone
  ? { viewport: { width: 390, height: 844 }, deviceScaleFactor: 1.5, isMobile: true, hasTouch: true, colorScheme: 'dark', permissions: ['clipboard-read', 'clipboard-write'] }
  : { viewport: { width: 2560, height: 1440 }, deviceScaleFactor: 1, colorScheme: 'dark', permissions: ['clipboard-read', 'clipboard-write'] }
let n = 0
async function person(b, label, headers) {
  const c = await b.newContext({ ...shape, ...(headers ? { extraHTTPHeaders: headers } : {}) })
  const p = await c.newPage()
  // Being refused is part of the walk.
  p.on('console', (m) => { if (['error', 'warning'].includes(m.type()) && !/40[13]/.test(m.text())) console.log(label, m.type(), m.text()) })
  p.on('pageerror', (e) => console.log(label, 'PAGEERROR', e.message))
  const cdp = await c.newCDPSession(p)
  await cdp.send('WebAuthn.enable')
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: { protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true, isUserVerified: true, automaticPresenceSimulation: true } })
  const shot = (name) => p.screenshot({ path: join(folder, `${kind}-${String(++n).padStart(2, '0')}-${name}.png`) })
  const account = async () => {
    if (phone) await p.locator('.bottom-nav button', { hasText: 'Settings' }).click()
    else await p.locator('button[aria-label="Settings"]').click()
    await p.locator('.account-row').click()
    await p.waitForSelector('.account .group')
  }
  return { p, c, shot, account, cdp, authenticatorId }
}
const ready = async (p) => { await p.waitForSelector('.pane'); await p.waitForTimeout(1500) }

;(async () => {
  const b = await chromium.launch()
  const goat = await person(b, 'owner', { 'Tailscale-User-Login': 'sam@example.com', 'Tailscale-User-Name': 'Sam Rivers' })
  let { p } = goat
  await p.goto(url); await p.waitForSelector('.signin'); await p.waitForTimeout(300)
  await goat.shot('welcome')
  await p.getByRole('button', { name: 'Continue as' }).click()
  await ready(p); await goat.shot('in')
  await goat.account(); await p.waitForTimeout(300); await goat.shot('account-empty')
  await p.getByRole('button', { name: 'Add a passkey' }).click()
  await p.waitForSelector('.account .switch-row'); await p.waitForTimeout(300); await goat.shot('passkey')
  await p.locator('.account .switch-row').click(); await p.waitForTimeout(500)
  await p.getByRole('button', { name: 'Sign in another device' }).click()
  await p.waitForSelector('.qr path[d^=M]'); await p.locator('.code-card').scrollIntoViewIfNeeded(); await p.waitForTimeout(300)
  await goat.shot('qr')
  const code = (await p.locator('.code-card output').textContent())
  // A second device, without Tailscale's word.
  const two = await person(b, 'second')
  await two.p.goto(url); await two.p.waitForSelector('.signin'); await two.p.waitForTimeout(300); await two.shot('signin')
  await two.p.getByRole('button', { name: 'Use a code' }).click(); await two.p.waitForTimeout(200)
  await two.p.locator('.signin input').fill('nope'); await two.p.keyboard.press('Enter'); await two.p.waitForTimeout(500); await two.shot('wrong')
  await two.p.locator('.signin input').fill(code.toLowerCase().replace('-', ' ')); await two.p.keyboard.press('Enter')
  await ready(two.p); await two.shot('second-in')
  await p.waitForTimeout(3500); await goat.shot('second-seen')
  // Recovery
  await p.getByRole('button', { name: 'Make a recovery code' }).click(); await p.waitForTimeout(500)
  await p.locator('.big-code').scrollIntoViewIfNeeded(); await goat.shot('recovery')
  await p.getByRole('button', { name: 'I saved it' }).click()
  // People
  await p.getByRole('button', { name: 'Invite someone' }).click()
  await p.locator('.entry-form input').fill('Robin'); await p.keyboard.press('Enter'); await p.waitForTimeout(700)
  await p.locator('.code-card').scrollIntoViewIfNeeded(); await goat.shot('invite')
  await p.getByRole('button', { name: 'Copy link' }).click()
  const link = await p.evaluate(() => navigator.clipboard.readText())
  const robin = await person(b, 'robin')
  await robin.p.goto(link); await robin.p.waitForSelector('.signin h1'); await robin.p.waitForTimeout(500); await robin.shot('name')
  await robin.p.getByRole('button', { name: 'Continue' }).click(); await robin.p.waitForTimeout(700); await robin.shot('offer')
  await robin.p.getByRole('button', { name: 'Make a passkey' }).click()
  await ready(robin.p); await robin.shot('robin-in')
  await robin.account(); await robin.p.waitForTimeout(300); await robin.shot('robin-account')
  await robin.p.getByRole('button', { name: 'Sign out', exact: true }).click()
  await robin.p.waitForSelector('.signin'); await robin.p.waitForTimeout(300)
  const kept = await robin.p.evaluate(() => Object.keys(localStorage).filter((k) => k.startsWith('wickit.doc')))
  if (kept.length) throw new Error(`left behind: ${kept}`)
  await robin.p.getByRole('button', { name: 'Sign in with a passkey' }).click()
  await ready(robin.p); await robin.shot('robin-back')
  // Signed out from afar
  await p.locator('.account').evaluate((e) => e.scrollTo(0, 0)); await p.waitForTimeout(300)
  await p.getByRole('button', { name: 'Sign out all others' }).click()
  await two.p.waitForSelector('.signin', { timeout: 5000 })
  await p.waitForTimeout(500)
  await p.locator('.account').evaluate((e) => e.scrollTo(0, 9999)); await p.waitForTimeout(300); await goat.shot('people')
  await p.getByRole('button', { name: 'Remove Robin' }).first().click(); await p.waitForTimeout(200); await goat.shot('remove')
  await p.getByRole('button', { name: 'Remove Robin' }).last().click()
  await robin.p.waitForSelector('.signin', { timeout: 5000 })
  await b.close()
  console.log(`${n} pictures in ${folder}`)
})().catch((e) => { console.error(e); process.exit(1) })
