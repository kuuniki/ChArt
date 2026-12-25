import { DirectError } from './errors'

const TRIES = 4
const TIMEOUT_MS = 10000
const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms))

/** Spaces requests out, letting a short burst through first. */
export class Limiter {
  private next = 0
  private readonly every: number
  private readonly burst: number

  constructor(perSecond: number, burst: number) {
    this.every = 1000 / perSecond
    this.burst = burst
  }

  async wait(): Promise<void> {
    const now = Date.now()
    // Unused time earns at most `burst` immediate requests.
    const slot = Math.max(this.next, now - this.every * (this.burst - 1))
    this.next = slot + this.every
    if (slot > now) await sleep(slot - now)
  }

  /** Holds everyone back after the exchange complained. */
  pause(ms: number): void {
    this.next = Math.max(this.next, Date.now() + ms)
  }
}

/** What `job` gives, or `instead` when it fails or takes longer than `ms`. For answers that are good to have, not needed. */
export const orElse = <T>(job: Promise<T>, ms: number, instead: T): Promise<T> =>
  Promise.race([job.catch(() => instead), sleep(ms).then(() => instead)])

/** Reports why an answer with status 200 is still a failure. */
export type Verdict = 'ok' | 'busy' | 'unknown' | 'bad'

/**
 * GET with limits, a timeout and retries. Exchanges often leave the CORS header off their 429 and 5xx
 * answers, which the browser reports as a plain network error, so those are retried with a pause as well.
 */
export async function getJson(
  url: string,
  who: string,
  limits: readonly Limiter[],
  judge: (body: unknown) => Verdict = () => 'ok',
  /** What an answer that is not 200 means at this exchange, or null for the usual reading. It may throw to end the tries. */
  refusal?: (status: number, body: unknown) => Verdict | null,
): Promise<unknown> {
  let busy = false
  for (let attempt = 0; attempt < TRIES; attempt++) {
    if (attempt > 0) limits[0]?.pause(400 * 2 ** attempt * (0.7 + Math.random() * 0.6))
    for (const l of limits) await l.wait()
    let status: number
    let body: unknown
    try {
      const res = await fetch(url, {
        cache: 'no-store',
        credentials: 'omit',
        referrerPolicy: 'no-referrer',
        signal: AbortSignal.timeout(TIMEOUT_MS),
      })
      status = res.status
      body = await res.json().catch(() => undefined)
    } catch {
      continue
    }
    if (status === 429 || status >= 500) {
      busy = status === 429
      continue
    }
    const said = status === 200 ? null : (refusal?.(status, body) ?? null)
    const verdict = said ?? (status === 404 ? 'unknown' : status === 200 && body !== undefined ? judge(body) : 'bad')
    if (verdict === 'ok') return body
    if (verdict === 'unknown') throw new DirectError(404, `${who} does not list this symbol.`)
    if (verdict === 'bad') throw new DirectError(502, `${who} sent an answer that could not be read.`)
    busy = true
  }
  throw busy
    ? new DirectError(503, `${who} asked for fewer requests. Try again in a minute.`)
    : new DirectError(502, `${who} could not be reached. Check your connection.`)
}
