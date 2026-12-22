/** Everything that changes on a tick lands here, so any number of updates costs one paint per frame. */
const jobs = new Set<() => void>()
let pending = 0

function run(): void {
  pending = 0
  const batch = [...jobs]
  jobs.clear()
  for (const job of batch) {
    try {
      job()
    } catch (error) {
      console.error(error)
    }
  }
}

export function onFrame(job: () => void): void {
  jobs.add(job)
  if (!pending) pending = requestAnimationFrame(run)
}

export function cancelFrame(job: () => void): void {
  jobs.delete(job)
}

const ticks = new Set<(nowMs: number) => void>()
let timer = 0

function tick(): void {
  timer = 0
  if (document.hidden || ticks.size === 0) return
  const now = Date.now()
  for (const t of ticks) t(now)
  timer = window.setTimeout(tick, 1000 - (Date.now() % 1000) + 5)
}

/** Calls back once a second, in step with the clock, while the page is visible. */
export function everySecond(fn: (nowMs: number) => void): () => void {
  ticks.add(fn)
  fn(Date.now())
  if (!timer) timer = window.setTimeout(tick, 1000 - (Date.now() % 1000) + 5)
  return () => {
    ticks.delete(fn)
  }
}

if (typeof document !== 'undefined') {
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && !timer) tick()
  })
}
