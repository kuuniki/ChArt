import { useEffect, useRef, useState } from 'preact/hooks'
import { api } from '../data/api'
import { formatWhen } from '../lib/format'
import type { Backup } from '../lib/types'
import { prefs } from '../state/app'
import { showToast } from '../state/ui'
import { Sure } from './Sure'

const said = (error: unknown): string => (error instanceof Error ? error.message : 'That did not work. Try again.')
const FEW = 3

function when(t: number): string {
  const text = formatWhen(t, prefs.value.zone)
  return text.includes(' ') ? text : `Today ${text}`
}
const size = (bytes: number): string => (bytes < 1e6 ? `${Math.max(1, Math.round(bytes / 1000))} KB` : `${(bytes / 1e6).toFixed(1)} MB`)

/** Part of Settings: copies of everything this person made. */
export function Backups() {
  const [list, setList] = useState<Backup[] | null>(null)
  const [all, setAll] = useState(false)
  const [asking, setAsking] = useState<number | File | null>(null)
  const [busy, setBusy] = useState(false)
  const picker = useRef<HTMLInputElement>(null)
  const load = async (): Promise<Backup[]> => {
    const { backups } = await api.backups()
    setList(backups)
    return backups
  }
  useEffect(() => void load().catch(() => {}), [])

  const restore = async (from: number | File) => {
    setAsking(null)
    setBusy(true)
    try {
      const before = list?.[0]?.made
      const { problems } = await (typeof from === 'number' ? api.restoreBackup(from) : api.restoreFile(from))
      const newest = (await load())[0]?.made
      const undo = newest !== undefined && newest !== before ? { label: 'Undo', run: () => void restore(newest) } : undefined
      const [first] = problems
      if (first) showToast(problems.length > 1 ? `${first} And ${problems.length - 1} more.` : first, undo)
      else showToast(typeof from === 'number' ? `Everything is as it was: ${when(from)}` : 'Everything from the file is back', undo)
    } catch (error) {
      showToast(said(error))
    }
    setBusy(false)
  }

  return (
    <section class="group backups">
      <h2>Backups</h2>
      <p class="lead">Made every day on your server: layouts, watchlists, drawings, alerts and indicators.</p>
      {list?.length === 0 && <p class="fine">The first one comes within the next hour.</p>}
      <ul>
        {(all ? list : list?.slice(0, FEW))?.map((b) => (
          <li key={b.made}>
            {asking === b.made ? (
              <Sure
                text={`Put everything back as it was: ${when(b.made)}? What you have now is saved first, so you can undo this.`}
                action="Put it back"
                busy={busy}
                harmless
                no={() => setAsking(null)}
                yes={() => void restore(b.made)}
              />
            ) : (
              <div class="entry">
                <span>
                  <b>{when(b.made)}</b>
                  <small>{size(b.size)}</small>
                </span>
                <a class="text-button" href={`/api/backups/${b.made}`} download aria-label={`Download the backup of ${when(b.made)}`}>
                  Download
                </a>
                <button type="button" class="text-button" disabled={busy} aria-label={`Put back the backup of ${when(b.made)}`} onClick={() => setAsking(b.made)}>
                  Put back
                </button>
              </div>
            )}
          </li>
        ))}
      </ul>
      {asking instanceof File && (
        <Sure
          text={`Put back everything from ${asking.name}? What you have now is saved first, so you can undo this.`}
          action="Put it back"
          busy={busy}
          harmless
          no={() => setAsking(null)}
          yes={() => void restore(asking)}
        />
      )}
      <div class="keys-actions">
        <a class="button quiet" href="/api/backups/now" download>
          Download my data
        </a>
        <button type="button" class="button quiet" disabled={busy} onClick={() => picker.current?.click()}>
          Restore from a file
        </button>
        {!all && list && list.length > FEW && (
          <button type="button" class="text-button" onClick={() => setAll(true)}>
            Show all {list.length}
          </button>
        )}
      </div>
      <input
        ref={picker}
        type="file"
        accept=".json,application/json"
        hidden
        onChange={(e) => {
          setAsking(e.currentTarget.files?.[0] ?? null)
          e.currentTarget.value = ''
        }}
      />
    </section>
  )
}
