import { fileURLToPath } from 'node:url'
import { build, type Plugin } from 'vite'

const NAME = 'push-sw.js'

/** Bundles push-sw.ts into one classic script at /push-sw.js, in the build and in dev. */
export function pushWorker(): Plugin {
  const entry = fileURLToPath(new URL('./push-sw.ts', import.meta.url))
  const bundle = async () => {
    const result = await build({
      configFile: false,
      publicDir: false,
      logLevel: 'warn',
      build: { write: false, target: 'es2022', lib: { entry, formats: ['iife'], name: 'push', fileName: () => NAME } },
    })
    const [output] = Array.isArray(result) ? result : [result]
    const chunk = output && 'output' in output ? output.output[0] : undefined
    if (chunk?.type !== 'chunk') throw new Error(`Could not build ${NAME}`)
    return chunk.code
  }
  return {
    name: 'push-worker',
    async generateBundle() {
      this.emitFile({ type: 'asset', fileName: NAME, source: await bundle() })
    },
    configureServer(server) {
      server.middlewares.use(`/${NAME}`, (_request, response, next) => {
        bundle().then((code) => response.setHeader('Content-Type', 'text/javascript').end(code), next)
      })
    },
  }
}
