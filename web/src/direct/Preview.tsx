import { useRef, useState } from 'preact/hooks'
import { api } from '../data/api'
import { NO_ALERTS } from '../lib/direct'
import { overlay, showToast } from '../state/ui'
import { Modal } from '../ui/Modal'
import { Sure } from '../ui/Sure'

/** The first part of Settings: what this is, and what it is not. */
export function AboutPreview() {
  return (
    <section class="group about">
      <h2>Preview</h2>
      <p>Crypto is live, straight from Coinbase and Kraken. What you make stays in this browser.</p>
      <p>Stocks, forex, alerts and your other devices come with Wickit on your NAS.</p>
    </section>
  )
}

/** Instead of a new alert that nothing would check. */
export function NoAlerts() {
  const close = () => {
    overlay.value = null
  }
  return (
    <Modal class="sheet ask" label="Alerts need your NAS" close={close}>
      <form
        onSubmit={(e) => {
          e.preventDefault()
          close()
        }}
      >
        <h2>Alerts need your NAS</h2>
        <p>{NO_ALERTS}</p>
        <div class="ask-actions">
          <button type="submit" class="button">
            OK
          </button>
        </div>
      </form>
    </Modal>
  )
}

const said = (error: unknown): string => (error instanceof Error ? error.message : 'That did not work. Try again.')

/** Part of Settings: takes the work of this browser along, also to a Wickit with a server. */
export function YourData() {
  const [asking, setAsking] = useState<File | null>(null)
  const [busy, setBusy] = useState(false)
  const picker = useRef<HTMLInputElement>(null)

  const download = async () => {
    try {
      const day = new Date().toISOString().slice(0, 10)
      const link = document.createElement('a')
      link.href = URL.createObjectURL(await api.copy())
      link.download = `wickit-${day}.json`
      link.click()
      setTimeout(() => URL.revokeObjectURL(link.href), 60_000)
    } catch (error) {
      showToast(said(error))
    }
  }
  const restore = async (file: Blob, words: string) => {
    setAsking(null)
    setBusy(true)
    try {
      const before = await api.copy()
      const { problems } = await api.restoreFile(file)
      showToast(problems[0] ?? words, { label: 'Undo', run: () => void restore(before, 'Everything is as it was') })
    } catch (error) {
      showToast(said(error))
    }
    setBusy(false)
  }

  return (
    <section class="group backups">
      <h2>Your data</h2>
      <p class="lead">Take your layouts, watchlists, drawings and indicators to your NAS or another browser: download them here, restore them there.</p>
      {asking && (
        <Sure
          text={`Put back everything from ${asking.name}? It replaces what you have here. You can undo this right after.`}
          action="Put it back"
          busy={busy}
          harmless
          no={() => setAsking(null)}
          yes={() => void restore(asking, 'Everything from the file is back')}
        />
      )}
      <div class="keys-actions">
        <button type="button" class="button quiet" onClick={() => void download()}>
          Download my data
        </button>
        <button type="button" class="button quiet" disabled={busy} onClick={() => picker.current?.click()}>
          Restore from a file
        </button>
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
