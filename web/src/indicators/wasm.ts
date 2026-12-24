/** The other half of `crates/indicators-wasm`: plain calls over shared buffers. */
import type { BarTuple, Hours } from '../lib/types'
import type { About, Code, Extras, Learned, Registry, Results } from './types'

interface Exports {
  memory: WebAssembly.Memory
  input(n: number): number
  text(n: number): number
  text_ptr(): number
  registry(): number
  /** Only in the build that runs scripts. */
  learn?(): number
  needs?(): number
  create(): number
  release(handle: number): void
  begin(handle: number, n: number, now: number): number
  advance(handle: number, count: number): number
  result(handle: number): number
  update(handle: number, now: number): number
  extras(handle: number): number
  results(handle: number): number
}

const FIELDS = 6
const seconds = () => Math.floor(Date.now() / 1000)

export class IndicatorEngine {
  private readonly x: Exports

  constructor(instance: WebAssembly.Instance) {
    this.x = instance.exports as unknown as Exports
  }

  registry(): Registry {
    return JSON.parse(this.read(this.x.registry())) as Registry
  }

  /** Reads a script. From then on `create` knows it by its id. */
  learn(code: Code): Learned {
    if (!this.x.learn) throw new Error('This engine does not run scripts')
    this.write(code)
    return JSON.parse(this.read(this.x.learn())) as Learned
  }

  /** The libraries that the code of a script builds on. */
  needs(source: string): { libraries: string[] } | { line: number; problem: string } {
    if (!this.x.needs) throw new Error('This engine does not run scripts')
    this.send(source)
    return JSON.parse(this.read(this.x.needs())) as ReturnType<IndicatorEngine['needs']>
  }

  /** Throws a sentence that can be shown as it is when a setting is not valid. */
  create(id: string, settings: Record<string, unknown>, tfSeconds: number, market: Hours = 'always', symbol?: About): number {
    this.write({ id, settings, tf: tfSeconds, market, ...(symbol ? { symbol } : {}) })
    const handle = this.x.create()
    if (handle < 0) throw new Error(this.read(-1 - handle))
    return handle
  }

  release(handle: number): void {
    this.x.release(handle)
  }

  /** Gets ready to run over all bars. `advance` does the work, `result` has what came out. */
  begin(handle: number, bars: readonly BarTuple[], now = seconds()): void {
    const n = bars.length
    const at = this.x.input(n)
    const input = new Float64Array(this.x.memory.buffer, at, n * FIELDS)
    for (let i = 0, k = 0; i < n; i++) {
      const b = bars[i]!
      input[k++] = b[0]
      input[k++] = b[1]
      input[k++] = b[2]
      input[k++] = b[3]
      input[k++] = b[4]
      input[k++] = b[5]
    }
    this.x.begin(handle, n, now)
  }

  /** Runs over the next `count` bars and returns how many are left; -1 when they are out of order. */
  advance(handle: number, count: number): number {
    return this.x.advance(handle, count)
  }

  /** Outputs one after another, `n` numbers each. NaN means no value. */
  result(handle: number, n: number, outputs: number): Float64Array | null {
    const out = this.x.result(handle)
    // Growing the memory detaches old views, so make a new one, and copy it before the next call.
    return out === 0 ? null : new Float64Array(this.x.memory.buffer, out, n * outputs).slice()
  }

  /** All of it at once. */
  compute(handle: number, bars: readonly BarTuple[], outputs: number, now?: number): Float64Array | null {
    this.begin(handle, bars, now)
    return this.advance(handle, bars.length) === 0 ? this.result(handle, bars.length, outputs) : null
  }

  /**
   * The newest bar changed or a later one began. `closed` has new numbers for the bar before, when the
   * end of that bar changed them. Null when the bar is older: compute again.
   */
  update(handle: number, b: BarTuple, outputs: number, now = seconds()): { row: Float64Array; closed: Float64Array | null } | null {
    const at = this.x.input(1)
    new Float64Array(this.x.memory.buffer, at, FIELDS).set(b)
    const out = this.x.update(handle, now)
    if (out === 0) return null
    const all = new Float64Array(this.x.memory.buffer, out, 2 * outputs + 1).slice()
    return { row: all.subarray(0, outputs), closed: all[outputs] ? all.subarray(outputs + 1) : null }
  }

  extras(handle: number): Extras {
    return JSON.parse(this.read(this.x.extras(handle))) as Extras
  }

  /** Null for everything that is not a strategy. */
  results(handle: number): Results | null {
    return JSON.parse(this.read(this.x.results(handle))) as Results | null
  }

  private write(value: unknown): void {
    this.send(JSON.stringify(value))
  }

  private send(text: string): void {
    const bytes = new TextEncoder().encode(text)
    const at = this.x.text(bytes.length)
    new Uint8Array(this.x.memory.buffer, at, bytes.length).set(bytes)
  }

  private read(length: number): string {
    return new TextDecoder().decode(new Uint8Array(this.x.memory.buffer, this.x.text_ptr(), length))
  }
}
