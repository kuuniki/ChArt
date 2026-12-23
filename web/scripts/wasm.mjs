// Builds the Rust indicators for the browser and puts them where the app imports them: once with
// Wickit's own indicators, and once as the engine for scripts from TradingView.
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, existsSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../../', import.meta.url))
const builds = [
  { to: `${root}web/src/indicators/indicators.wasm`, flags: ['--no-default-features'] },
  { to: `${root}web/src/indicators/scripts.wasm`, flags: [] },
]
if (spawnSync('cargo', ['--version']).status !== 0) {
  // The container build compiles them in another stage and copies the files in.
  if (builds.every((b) => existsSync(b.to))) process.exit(0)
  console.error('The indicators need Rust: install it from https://rustup.rs, then run this again.')
  process.exit(1)
}
const target = 'wasm32-unknown-unknown'
for (const { to, flags } of builds) {
  execFileSync('cargo', ['build', '--release', '--locked', '--quiet', '--target', target, '-p', 'wickit-indicators-wasm', ...flags], {
    cwd: root,
    stdio: 'inherit',
    // Flags for the server's processor mean nothing here.
    env: { ...process.env, RUSTFLAGS: '' },
  })
  copyFileSync(`${process.env.CARGO_TARGET_DIR ?? `${root}target`}/${target}/release/wickit_indicators_wasm.wasm`, to)
}
