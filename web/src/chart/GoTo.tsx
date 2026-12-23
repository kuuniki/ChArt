import { useState } from 'preact/hooks'
import { isDaily, tfName, tfSeconds } from '../lib/timeframe'
import { wallClock, type Zone } from '../lib/format'
import { activeChart, prefs } from '../state/app'
import { activeController } from '../state/charts'
import { moveReplay, replay } from '../state/replay'
import { overlay, showToast } from '../state/ui'
import { Modal } from '../ui/Modal'

const DAY = 86400
const BACK = [
  { name: '1 week ago', days: 7 },
  { name: '1 month ago', days: 30 },
  { name: '3 months ago', days: 91 },
  { name: '1 year ago', days: 365 },
]

/** What the two fields say, in the time zone of the charts. NaN without a date. */
export function readMoment(date: string, time: string, zone: Zone): number {
  const text = `${date}T${time || '00:00'}:00`
  return Date.parse(zone === 'utc' ? `${text}Z` : text) / 1000
}

export function GoTo() {
  const { tf } = activeChart.value
  const daily = isDaily(tf)
  const zone = daily ? 'utc' : prefs.value.zone
  // A market that is closed, or a feed that is behind, has nothing up to this minute.
  const now = Math.min(Date.now() / 1000, (activeController.value?.newest ?? Infinity) + tfSeconds(tf))
  const show = (t: number) => wallClock(t, zone).toISOString()
  const [date, setDate] = useState(show(replay.value?.until ?? now - 30 * DAY).slice(0, 10))
  const [time, setTime] = useState('00:00')
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState('')
  const close = () => {
    overlay.value = null
  }

  const go = async (to: number) => {
    const ctl = activeController.peek()
    if (!ctl || Number.isNaN(to)) return
    if (to > now) return setProblem('That day is still to come.')
    setProblem('')
    setBusy(true)
    const answer = await ctl.reach(to)
    setBusy(false)
    if (answer === 'far') return setProblem(`That is too far back for bars of ${tfName(tf)}. Pick a larger timeframe first.`)
    if (answer === 'failed') return setProblem('The older bars did not load. Try again.')
    close()
    if (answer === 'start') showToast('The history starts here.')
    if (replay.peek()) moveReplay(to + tfSeconds(tf))
    else ctl.goTo(to)
  }

  return (
    <Modal class="sheet ask" label="Go to a date" close={close}>
      <form
        onSubmit={(e) => {
          e.preventDefault()
          void go(readMoment(date, daily ? '' : time, zone))
        }}
      >
        <h2>Go to a date</h2>
        <div class="back-row" role="group" aria-label="How long ago">
          {BACK.map((b) => (
            <button type="button" class="chip" key={b.name} disabled={busy} onClick={() => void go(now - b.days * DAY)}>
              {b.name}
            </button>
          ))}
        </div>
        <div class="moment-row">
          <label>
            <span>Date</span>
            <input type="date" required value={date} max={show(now).slice(0, 10)} onInput={(e) => setDate(e.currentTarget.value)} />
          </label>
          {!daily && (
            <label>
              <span>Time{zone === 'utc' ? ' (UTC)' : ''}</span>
              <input type="time" value={time} onInput={(e) => setTime(e.currentTarget.value)} />
            </label>
          )}
        </div>
        {problem && (
          <p class="ask-problem" role="alert">
            {problem}
          </p>
        )}
        <div class="ask-actions">
          <button type="button" class="button quiet" onClick={close}>
            Cancel
          </button>
          <button type="submit" class="button" disabled={busy || !date}>
            {busy ? 'Loading older bars' : 'Go'}
          </button>
        </div>
      </form>
    </Modal>
  )
}
