import { useEffect, useRef, useState } from 'preact/hooks'
import { api } from '../data/api'
import { providers, sourcesChanged } from '../data/market'
import { formatStamp } from '../lib/format'
import type { KeyForm, KeyReport } from '../lib/types'

const said = (error: unknown): KeyReport => ({
  ok: false,
  message: error instanceof Error ? error.message : 'Something went wrong. Try again.',
})

/** The keys of every source that needs some. Null while they load. */
export function useKeyForms(): { forms: KeyForm[] | null; error: string; reload: () => void } {
  const [forms, setForms] = useState<KeyForm[] | null>(null)
  const [error, setError] = useState('')
  const reload = () => {
    api.keys().then(
      (list) => {
        setForms(list)
        setError('')
      },
      (e: unknown) => setError(said(e).message),
    )
  }
  useEffect(reload, [])
  return { forms, error, reload }
}

/** Adds, tests, replaces and removes the keys of one source. */
export function Keys({ form, reload }: { form: KeyForm; reload: () => void }) {
  const [mode, setMode] = useState<'rest' | 'form' | 'remove'>('rest')
  const [busy, setBusy] = useState(false)
  const [report, setReport] = useState<KeyReport | null>(null)
  const status = providers.value.find((p) => p.id === form.provider)?.status

  const run = async (job: () => Promise<KeyReport>, changes: boolean) => {
    setBusy(true)
    setReport(null)
    let result: KeyReport
    try {
      result = await job()
    } catch (error) {
      result = said(error)
    }
    setBusy(false)
    setReport(result)
    if (!changes || !result.ok) return
    setMode('rest')
    reload()
    void sourcesChanged()
  }
  const go = (to: typeof mode) => {
    setReport(null)
    setMode(to)
  }

  return (
    <div class="keys">
      {mode === 'form' && (
        <NewKeys form={form} busy={busy} report={report} cancel={() => go('rest')} save={(fields) => void run(() => api.saveKeys(form.provider, fields), true)} />
      )}
      {mode === 'remove' && (
        <div class="keys-ask" role="group" aria-label={`Remove the ${form.name} keys`}>
          <p>Remove these keys from the server? Charts from {form.name} stop until you add new ones.</p>
          <div class="keys-actions">
            <button type="button" class="button quiet" onClick={() => go('rest')}>
              Keep them
            </button>
            <button
              type="button"
              class="button danger"
              disabled={busy}
              onClick={() =>
                void run(async () => {
                  await api.removeKeys(form.provider)
                  return { ok: true, message: 'The keys are removed.' }
                }, true)
              }
            >
              Remove keys
            </button>
          </div>
        </div>
      )}
      {mode === 'rest' && (
        <div class="keys-actions">
          {form.configured ? (
            <>
              <button
                type="button"
                class="button quiet"
                disabled={busy}
                title={form.saved_at ? `Saved ${formatStamp(form.saved_at, 'local', true)}` : undefined}
                onClick={() => void run(() => api.testKeys(form.provider), status === 'down')}
              >
                {busy ? 'Testing' : 'Test keys'}
              </button>
              <button type="button" class="button quiet" disabled={busy} onClick={() => go('form')}>
                Replace
              </button>
              <button type="button" class="text-button danger" disabled={busy} onClick={() => go('remove')}>
                Remove
              </button>
            </>
          ) : (
            <button type="button" class="button" onClick={() => go('form')}>
              Add keys
            </button>
          )}
        </div>
      )}
      {mode !== 'form' && <Report report={report} />}
    </div>
  )
}

function Report({ report }: { report: KeyReport | null }) {
  return (
    <p class="keys-report" role="status" data-ok={report?.ok}>
      {report?.message}
    </p>
  )
}

function NewKeys({
  form,
  busy,
  report,
  save,
  cancel,
}: {
  form: KeyForm
  busy: boolean
  report: KeyReport | null
  save: (fields: Record<string, string>) => void
  cancel: () => void
}) {
  const [values, setValues] = useState<Record<string, string>>({})
  const box = useRef<HTMLFormElement>(null)
  useEffect(() => box.current?.scrollIntoView({ block: 'nearest', behavior: 'smooth' }), [])
  const full = form.fields.every((f) => !f.required || values[f.id]?.trim())
  return (
    <form
      ref={box}
      class="keys-form"
      onSubmit={(e) => {
        e.preventDefault()
        if (!full || busy) return
        const given = form.fields.map((f) => [f.id, values[f.id]?.trim() ?? ''] as const)
        save(Object.fromEntries(given.filter(([, v]) => v)))
      }}
    >
      <ol>
        {form.steps.map((s) => (
          <li key={s}>{s}</li>
        ))}
      </ol>
      <a class="button quiet" href={form.url} target="_blank" rel="noopener noreferrer">
        Open {form.name}
      </a>
      {form.fields.map((f) => (
        <label key={f.id}>
          <span>
            {f.label}
            {!f.required && ' (optional)'}
          </span>
          <input
            {...(f.secret ? { type: 'password' as const } : { type: 'text' as const })}
            name={`${form.provider}-${f.id}`}
            autocomplete="off"
            autocapitalize="off"
            autocorrect="off"
            spellcheck={false}
            maxLength={300}
            value={values[f.id] ?? ''}
            onInput={(e) => {
              const { value } = e.currentTarget
              setValues((v) => ({ ...v, [f.id]: value }))
            }}
          />
          {f.help && <small>{f.help}</small>}
        </label>
      ))}
      <p class="fine">Keys are stored encrypted on your server. No device can read them back.</p>
      <Report report={report} />
      <div class="keys-actions">
        <button type="submit" class="button" disabled={!full || busy}>
          {busy ? 'Testing' : 'Test and save'}
        </button>
        <button type="button" class="button quiet" disabled={busy} onClick={cancel}>
          Cancel
        </button>
      </div>
    </form>
  )
}
