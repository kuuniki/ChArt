/** The other half of `crates/indicators-wasm`: plain calls over shared buffers. */
import type { BarTuple, Hours } from '../lib/types'
import type { Extras, Registry } from './types'

interface Exports {
  memory: WebAssembly.Memory
  input(n: number): number
  text(n: number): number
  text_ptr(): number
  registry(): number
  create(): number
  release(handle: number): void
  compute(handle: number, n: number): number
  update(handle: number): number
  extras(handle: number): number
}

const FIELDS = 6

export class IndicatorEngine {
  private readonly x: Exports

  constructor(instance: WebAssembly.Instance) {
    this.x = instance.exports as unknown as Exports
  }

  registry(): Registry {
    return JSON.parse(this.read(this.x.registry())) as Registry
  }

  /** Throws a sentence that can be shown as it is when a setting is not valid. */
  create(id: string, settings: Record<string, unknown>, tfSeconds: number, market: Hours = 'always'): number {
    const bytes = new TextEncoder().encode(JSON.stringify({ id, settings, tf: tfSeconds, market }))
    const at = this.x.text(bytes.length)
    new Uint8Array(this.x.memory.buffer, at, bytes.length).set(bytes)
    const handle = this.x.create()
    if (handle < 0) throw new Error(this.read(-1 - handle))
    return handle
  }

  release(handle: number): void {
    this.x.release(handle)
  }

  /** Outputs one after another, `bars.length` numbers each. NaN means no value. */
  compute(handle: number, bars: readonly BarTuple[], outputs: number): Float64Array | null {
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
    const out = this.x.compute(handle, n)
    // Growing the memory detaches old views, so make a new one, and copy it before the next call.
    return out === 0 ? null : new Float64Array(this.x.memory.buffer, out, n * outputs).slice()
  }

  /** The newest bar changed or a later one began. Null when the bar is older: compute again. */
  update(handle: number, b: BarTuple, outputs: number): Float64Array | null {
    const at = this.x.input(1)
    new Float64Array(this.x.memory.buffer, at, FIELDS).set(b)
    const out = this.x.update(handle)
    return out === 0 ? null : new Float64Array(this.x.memory.buffer, out, outputs).slice()
  }

  extras(handle: number): Extras {
    return JSON.parse(this.read(this.x.extras(handle))) as Extras
  }

  private read(length: number): string {
    return new TextDecoder().decode(new Uint8Array(this.x.memory.buffer, this.x.text_ptr(), length))
  }
}
