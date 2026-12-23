// Builds the Rust indicators for the browser and puts them where the app imports them.
import { execFileSync, spawnSync } from 'node:child_process'
import { copyFileSync, existsSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../../', import.meta.url))
const out = `${root}web/src/indicators/indicators.wasm`
if (spawnSync('cargo', ['--version']).status !== 0) {
  // The container build compiles it in another stage and copies the file in.
  if (existsSync(out)) process.exit(0)
  console.error('The indicators need Rust: install it from https://rustup.rs, then run this again.')
  process.exit(1)
}
const target = 'wasm32-unknown-unknown'
execFileSync('cargo', ['build', '--release', '--locked', '--quiet', '--target', target, '-p', 'wickit-indicators-wasm'], {
  cwd: root,
  stdio: 'inherit',
  // Flags for the server's processor mean nothing here.
  env: { ...process.env, RUSTFLAGS: '' },
})
copyFileSync(`${process.env.CARGO_TARGET_DIR ?? `${root}target`}/${target}/release/wickit_indicators_wasm.wasm`, out)
