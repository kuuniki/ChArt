import {
  defaultHorzScaleBehavior,
  type IHorzScaleBehavior,
  type Time,
  type TickMarkWeightValue,
} from 'lightweight-charts'
import { wallClock, type Zone } from '../lib/format'

const Base = defaultHorzScaleBehavior()
type Points = Parameters<IHorzScaleBehavior<Time>['fillWeightsForPoints']>[0]

function weigh(now: Date, before: Date): number {
  if (now.getUTCFullYear() !== before.getUTCFullYear()) return 70
  if (now.getUTCMonth() !== before.getUTCMonth()) return 60
  if (now.getUTCDate() !== before.getUTCDate()) return 50
  const minute = (d: Date) => Math.floor(d.getTime() / 60000)
  const a = minute(now)
  const b = minute(before)
  const steps: [number, number][] = [
    [720, 33],
    [360, 32],
    [180, 31],
    [60, 30],
    [30, 22],
    [5, 21],
    [1, 20],
  ]
  for (const [size, weight] of steps) if (Math.floor(a / size) !== Math.floor(b / size)) return weight
  return 0
}

/**
 * The library only knows UTC, so it would put the day label at UTC midnight. Shifting the bar times
 * instead would repeat an hour every autumn, which it rejects. Weighing the marks by local wall-clock
 * time keeps real timestamps and puts labels on local days and hours.
 */
export class ZonedTimeScale extends Base {
  zone: Zone = 'local'
  daily = false

  override fillWeightsForPoints(points: Points, start: number): void {
    const at = (i: number) => wallClock(Number(this.key(points[i]!.time)), this.daily ? 'utc' : this.zone)
    if (points.length === 0) return
    let before = start > 0 ? at(start - 1) : null
    for (let i = start; i < points.length; i++) {
      const now = at(i)
      if (before) points[i]!.timeWeight = weigh(now, before) as TickMarkWeightValue
      before = now
    }
    if (start === 0 && points.length > 1) {
      const first = at(0)
      const gap = at(1).getTime() - first.getTime()
      points[0]!.timeWeight = weigh(first, new Date(first.getTime() - gap)) as TickMarkWeightValue
    }
  }
}
