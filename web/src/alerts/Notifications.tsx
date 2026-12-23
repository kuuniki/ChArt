import { useSignal } from '@preact/signals'
import { useEffect } from 'preact/hooks'
import { api } from '../data/api'
import { formatWhen } from '../lib/format'
import { device, prefs, toggleSound } from '../state/app'
import { showToast } from '../state/ui'
import { checkPush, devices, helpFor, loadDevices, pushState, thisDevice, turnOff, turnOn } from './push'

/** Part of Settings: this device's notifications, and the other devices that get them. */
export function Notifications() {
  const state = pushState.value
  const busy = useSignal(false)
  const problem = useSignal('')
  const help = state && helpFor(state)
  const mine = thisDevice.value
  const others = devices.value.filter((d) => d.id !== mine)
  const own = devices.value.find((d) => d.id === mine)

  useEffect(() => {
    void checkPush().catch(() => {})
    void loadDevices().catch(() => {})
  }, [])

  const work = (job: () => Promise<void>) => {
    if (busy.value) return
    busy.value = true
    problem.value = ''
    job()
      .catch((e: unknown) => {
        problem.value = e instanceof Error ? e.message : 'That did not work.'
      })
      .finally(() => {
        busy.value = false
      })
  }

  return (
    <>
      {help ? (
        <div class="alert-help">
          <p>{help.title}</p>
          <ol>
            {help.steps.map((s) => (
              <li key={s}>{s}</li>
            ))}
          </ol>
        </div>
      ) : (
        <button
          type="button"
          class="switch-row"
          role="switch"
          aria-checked={state === 'on'}
          disabled={state === null || busy.value}
          onClick={() => work(state === 'on' ? turnOff : turnOn)}
        >
          <span>
            Notifications on this device
            <small>Alerts arrive here, also when Wickit is closed.</small>
          </span>
          <i class="switch" />
        </button>
      )}
      {(problem.value || own?.problem) && (
        <p class="alert" role="alert">
          {problem.value || own?.problem}
        </p>
      )}
      {state === 'on' && mine && (
        <button
          type="button"
          class="button quiet alert-test"
          disabled={busy.value}
          onClick={() =>
            work(async () => {
              await api.testDevice(mine)
              showToast('Test sent. It should show up in a few seconds.')
            })
          }
        >
          Send a test
        </button>
      )}
      <button type="button" class="switch-row" role="switch" aria-checked={device.value.sound} onClick={toggleSound}>
        <span>
          Sound
          <small>Plays when an alert goes off while Wickit is open here.</small>
        </span>
        <i class="switch" />
      </button>
      {others.length > 0 && (
        <ul class="alert-devices" aria-label="Other devices">
          {others.map((d) => (
            <li key={d.id}>
              <span>
                <b>{d.name}</b>
                <small>{d.problem ?? (d.sent ? `Last notification ${formatWhen(d.sent, prefs.value.zone)}` : `Added ${formatWhen(d.made, prefs.value.zone)}`)}</small>
              </span>
              <button
                type="button"
                class="text-button danger"
                aria-label={`Remove ${d.name}`}
                onClick={() =>
                  work(async () => {
                    await api.removeDevice(d.id)
                    await loadDevices()
                  })
                }
              >
                Remove
              </button>
            </li>
          ))}
        </ul>
      )}
    </>
  )
}
