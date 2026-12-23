/** Long calculations in small parts, a few milliseconds per frame, so that the page stays smooth. */
type Part = () => boolean

const PER_FRAME = 9
/** What may run right away, before the first frame shows. Nearly every indicator is done by then. */
const AT_ONCE = 24
const parts = new Set<Part>()
let pending = 0
let left = AT_ONCE

function run(): void {
  pending = 0
  left = AT_ONCE
  const until = performance.now() + PER_FRAME
  while (parts.size && performance.now() < until) {
    // In turns, so that one long script does not keep the others waiting.
    for (const part of [...parts]) {
      if (parts.has(part) && part()) parts.delete(part)
      if (performance.now() >= until) break
    }
  }
  if (parts.size) pending = requestAnimationFrame(run)
}

/** Calls `part` until it says that it is done: now if there is time, otherwise in the next frames. Each call should take a millisecond or two. */
export function work(part: Part): void {
  let done = false
  while (!done && left > 0) {
    const start = performance.now()
    done = part()
    left -= performance.now() - start
  }
  if (done) parts.delete(part)
  else parts.add(part)
  pending ||= requestAnimationFrame(run)
}

export function stopWork(part: Part): void {
  parts.delete(part)
}
