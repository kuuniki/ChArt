import { beforeEach, expect, it, vi } from 'vitest'

let frames: (() => void)[] = []
const next = () => {
  const now = frames
  frames = []
  for (const f of now) f()
}
beforeEach(() => {
  frames = []
  vi.resetModules()
  vi.stubGlobal('requestAnimationFrame', (f: () => void) => frames.push(f))
})

it('draws once for any number of calls', async () => {
  const { onFrame } = await import('../src/lib/frame')
  const job = vi.fn()
  onFrame(job)
  onFrame(job)
  next()
  next()
  expect(job).toHaveBeenCalledTimes(1)
})

it('gives charts with new prices their turn, a few in each frame, and nobody waits for ever', async () => {
  const { inTurn, onFrame, cancelFrame } = await import('../src/lib/frame')
  const done: number[] = []
  const charts = Array.from({ length: 10 }, (_, i) => () => void done.push(i))
  charts.forEach(inTurn)
  // The first ones have new prices again before the last ones had their turn.
  next()
  charts.slice(0, 4).forEach(inTurn)
  expect(done).toEqual([0, 1, 2, 3])
  next()
  cancelFrame(charts[9]!)
  // What the person does comes at once.
  onFrame(charts[2]!)
  next()
  expect(done).toEqual([0, 1, 2, 3, 4, 5, 6, 7, 2, 8, 0, 1])
  next()
  expect(done.slice(12)).toEqual([3])
  expect(frames).toEqual([])
})
