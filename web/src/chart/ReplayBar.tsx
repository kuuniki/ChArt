import { formatStamp } from '../lib/format'
import { isDaily } from '../lib/timeframe'
import { activeChart, prefs } from '../state/app'
import { endReplay, nextSpeed, picking, playPause, replay, stepReplay, type Replay } from '../state/replay'
import { isPhone, overlay } from '../state/ui'
import { Icon } from '../ui/Icon'
import type { IconName } from '../ui/icon-names'

/** The buttons of the replay, or the question where it starts. Null when the chart is live. */
export function ReplayBar() {
  const r = replay.value
  if (picking.value) {
    return (
      <div class="replay" role="status">
        <Icon name="spiral-calendar" />
        <span>{isPhone.value ? 'Tap' : 'Click'} the bar to start from</span>
        <button type="button" class="text-button end" onClick={() => (picking.value = false)}>
          Cancel
        </button>
      </div>
    )
  }
  return r && <Controls r={r} />
}

function Controls({ r }: { r: Replay }) {
  const daily = isDaily(activeChart.value.tf)
  // The moment itself is the end of the last bar, which on a daily chart is the next day.
  const stamp = formatStamp(daily ? r.until - 1 : r.until, prefs.value.zone, daily)
  // Without the day of the week it fits next to the buttons of a phone.
  const at = isPhone.value ? stamp.slice(4) : stamp
  return (
    <div class="replay" role="group" aria-label="Bar replay">
      <Key icon="last-track-button" label="One bar back" hint="←" run={() => stepReplay(-1)} />
      <Key icon={r.playing ? 'pause-button' : 'play-button'} label={r.playing ? 'Pause' : 'Play'} hint="Space" run={playPause} />
      <Key icon="next-track-button" label="One bar on" hint="→" run={() => stepReplay(1)} />
      <button type="button" class="tool speed" title="Bars a second" aria-label={`${r.speed} bars a second. Change the speed`} onClick={nextSpeed}>
        {r.speed}×
      </button>
      <button type="button" class="tool moment" title="Go to a date (Alt+G)" onClick={() => (overlay.value = { kind: 'goto' })}>
        {at}
      </button>
      <button type="button" class="text-button end" aria-label="End replay" onClick={endReplay}>
        {isPhone.value ? 'End' : 'End replay'}
      </button>
    </div>
  )
}

function Key({ icon, label, hint, run }: { icon: IconName; label: string; hint: string; run: () => void }) {
  return (
    <button type="button" class="square" title={`${label} ( ${hint} )`} aria-label={label} onClick={run}>
      <Icon name={icon} />
    </button>
  )
}
