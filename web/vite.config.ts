import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join } from 'node:path'
import { brotliCompressSync, gzipSync } from 'node:zlib'
import preact from '@preact/preset-vite'
import { defineConfig, type Plugin } from 'vite'
import { ICON_NAMES } from './src/ui/icon-names.ts'

const require = createRequire(import.meta.url)

// Only the icons listed in icon-names.ts reach the bundle; the full set is several megabytes.
function fluentIcons(): Plugin {
  const id = 'virtual:fluent-icons'
  return {
    name: 'fluent-icons',
    resolveId: (source) => (source === id ? `\0${id}` : undefined),
    load(resolved) {
      if (resolved !== `\0${id}`) return undefined
      const set = JSON.parse(readFileSync(require.resolve('@iconify-json/fluent-emoji-flat/icons.json'), 'utf8')) as {
        icons: Record<string, { body: string }>
      }
      const used: Record<string, string> = {}
      for (const name of ICON_NAMES) {
        const icon = set.icons[name]
        if (!icon) throw new Error(`Unknown Fluent Emoji Flat icon: ${name}`)
        used[name] = icon.body
      }
      return `export default ${JSON.stringify(used)}`
    },
  }
}

// The page waits for the font. Without this the browser hears of it only after it has read the styles.
function earlyFont(): Plugin {
  return {
    name: 'early-font',
    apply: 'build',
    transformIndexHtml: {
      order: 'post',
      handler: (_, { bundle }) => {
        const font = Object.keys(bundle ?? {}).find((f) => /-latin-wght-normal-[^/]*\.woff2$/.test(f))
        if (!font) throw new Error('The font is not where it was')
        return [{ tag: 'link', attrs: { rel: 'preload', href: `/${font}`, as: 'font', type: 'font/woff2', crossorigin: '' }, injectTo: 'head' }]
      },
    },
  }
}

// The server picks up .br and .gz files as they are, so the NAS never compresses anything itself.
function precompress(): Plugin {
  let out = 'dist'
  return {
    name: 'precompress',
    apply: 'build',
    configResolved: (config) => {
      out = join(config.root, config.build.outDir)
    },
    closeBundle() {
      for (const file of readdirSync(out, { recursive: true, encoding: 'utf8' })) {
        if (!/\.(js|css|html|svg|webmanifest|wasm)$/.test(file)) continue
        const body = readFileSync(join(out, file))
        if (body.length < 1024) continue
        writeFileSync(join(out, `${file}.br`), brotliCompressSync(body))
        writeFileSync(join(out, `${file}.gz`), gzipSync(body, { level: 9 }))
      }
    },
  }
}

const backend = process.env['WICKIT_BACKEND'] ?? 'http://127.0.0.1:8095'

export default defineConfig({
  plugins: [preact(), fluentIcons(), earlyFont(), precompress()],
  define: { __BUILT__: Math.floor(Date.now() / 1000) },
  build: { target: 'es2022', assetsInlineLimit: 0, chunkSizeWarningLimit: 700 },
  server: {
    host: '127.0.0.1',
    proxy: { '/api': backend, '/healthz': backend, '/ws': { target: backend, ws: true } },
  },
})
