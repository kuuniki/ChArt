// Prepares a finished build for GitHub Pages: node scripts/pages.mjs dist /ChArt/
// Pages cannot send headers, so the policy the server would send goes into the document.
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const [dir = 'dist', base = '/'] = process.argv.slice(2)
if (!/^\/([\w.-]+\/)*$/.test(base)) throw new Error(`The base path must start and end with a slash: ${base}`)

const CSP = [
  "default-src 'none'",
  "script-src 'self' 'wasm-unsafe-eval'",
  // Lightweight Charts adds a style element for its logo.
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' data: blob:",
  "font-src 'self'",
  "connect-src 'self' https://api.exchange.coinbase.com https://api.kraken.com " +
    'wss://ws-feed.exchange.coinbase.com wss://ws.kraken.com',
  "manifest-src 'self'",
  "worker-src 'self'",
  "base-uri 'none'",
  "form-action 'none'",
].join('; ')

const files = readdirSync(dir, { recursive: true, encoding: 'utf8' })
const edit = (file, change) => {
  const path = join(dir, file)
  if (!existsSync(path)) return
  const before = readFileSync(path, 'utf8')
  const after = change(before)
  if (after !== before) writeFileSync(path, after)
}

// Pages compresses by itself, and these copies would be out of date after the edits below.
for (const file of files) if (/\.(br|gz)$/.test(file)) rmSync(join(dir, file))

edit('index.html', (html) => {
  const stray = [...html.matchAll(/(?:src|href)="(\/[^"]*)"/g)].map((m) => m[1]).filter((p) => !p.startsWith(base))
  if (stray.length) throw new Error(`Built for another base path than ${base}: ${stray.join(', ')}`)
  const charset = /<meta charset="[^"]*" ?\/?>/.exec(html)?.[0]
  if (!charset || /<script(?![^>]*\bsrc=)/.test(html))
    throw new Error('The policy does not cover inline scripts, or the charset tag to put it after is missing.')
  if (html.includes('Content-Security-Policy')) return html
  return html.replace(
    charset,
    `${charset}\n    <meta http-equiv="Content-Security-Policy" content="${CSP}" />\n` +
      '    <meta name="referrer" content="no-referrer" />',
  )
})

if (base !== '/') {
  const moved = (path) => (path.startsWith('/') && !path.startsWith(base) ? base + path.slice(1) : path)
  edit('manifest.webmanifest', (text) => {
    const m = JSON.parse(text)
    for (const key of ['id', 'start_url', 'scope']) if (m[key]) m[key] = moved(m[key])
    for (const icon of m.icons ?? []) icon.src = moved(icon.src)
    return JSON.stringify(m, null, 2)
  })
  edit('sw.js', (text) =>
    text
      .replace(/'(\/[^']*)'/g, (_, path) => `'${moved(path)}'`)
      .replace('/\\/assets\\/', `/${base.replaceAll('/', '\\/')}assets\\/`),
  )
  for (const file of files)
    if (/^assets\/.*\.js$/.test(file))
      edit(file, (text) => text.replace(/(["'`])\/sw\.js\1/g, (_, quote) => `${quote}${base}sw.js${quote}`))
}

// Unknown addresses open the app instead of GitHub's own error page.
writeFileSync(join(dir, '404.html'), readFileSync(join(dir, 'index.html')))
