import { useEffect, useRef, useState } from 'preact/hooks'
import { api } from '../data/api'
import { isCode, linksIn, wantedIn } from '../lib/links'
import { activeChart } from '../state/app'
import { bringIn, codeDrafts, fetching, forgetJobs, jobs, showScript, type Job } from '../state/scripts'
import { isPhone, openSettings, overlay, showToast } from '../state/ui'
import { Icon } from '../ui/Icon'
import { Modal } from '../ui/Modal'
import { PopularBlock } from './Popular'
import type { FoundScript } from './types'

type Hits = { state: 'idle' | 'busy' | 'done'; list: FoundScript[] } | { state: 'failed'; message: string; list: FoundScript[] }

const likes = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 })
const canPaste = typeof navigator.clipboard?.readText === 'function'

/** Brings indicators in from TradingView: by link, one or many at once, or by name. */
export function ImportSheet({ text }: { text: string }) {
  const [query, setQuery] = useState(text)
  const [hits, setHits] = useState<Hits>({ state: 'idle', list: [] })
  const [attempt, setAttempt] = useState(0)
  const input = useRef<HTMLInputElement>(null)
  const words = query.trim()
  const linked = jobs.value.filter((j) => !('part' in j.wanted))
  const on = fetching.value
  const close = () => {
    overlay.value = null
  }
  const writeCode = () => {
    overlay.value = { kind: 'code', id: null }
  }

  useEffect(() => forgetJobs, [])
  useEffect(() => {
    // On a phone the keyboard would hide what to do here.
    if (!isPhone.peek() || text) input.current?.focus()
  }, [])

  useEffect(() => {
    if (!on || words.length < 2 || linksIn(words).length) {
      setHits({ state: 'idle', list: [] })
      return
    }
    const stop = new AbortController()
    setHits((now) => ({ state: 'busy', list: now.list }))
    const t = setTimeout(() => {
      api
        .findScripts(words, stop.signal)
        .then((list) => setHits({ state: 'done', list }))
        .catch((error: unknown) => {
          if (!stop.signal.aborted) setHits({ state: 'failed', message: error instanceof Error ? error.message : 'The search failed.', list: [] })
        })
    }, 300)
    return () => {
      clearTimeout(t)
      stop.abort()
    }
  }, [words, on, attempt])

  /** True when the text held links or code, which start at once. */
  const take = (given: string): boolean => {
    if (isCode(given)) {
      codeDrafts.set('', given)
      writeCode()
      return true
    }
    const list = wantedIn(given)
    if (!list.length) return false
    setQuery('')
    void bringIn(
      list.map((wanted) => ({ key: 'link' in wanted ? wanted.link : wanted.name, wanted })),
      list.length === 1 ? 'close' : 'no',
    )
    return true
  }
  const paste = async () => {
    try {
      const given = (await navigator.clipboard.readText()).trim()
      if (!given) showToast('There is nothing to paste. Copy the link of an indicator first.')
      else if (!take(given)) setQuery(given.split('\n')[0]!.slice(0, 100))
    } catch {
      showToast('The browser did not allow this. Hold the field and choose Paste.')
      input.current?.focus()
    }
  }

  return (
    <Modal class="sheet search import" label="Add from TradingView" close={close}>
      <div class="search-box">
        <Icon name="link" />
        <input
          ref={input}
          type="text"
          enterkeyhint="go"
          autocomplete="off"
          autocapitalize="off"
          autocorrect="off"
          spellcheck={false}
          placeholder="Paste a link, or type a name"
          aria-label="TradingView link or name"
          value={query}
          onPaste={(e) => {
            if (take(e.clipboardData?.getData('text') ?? '')) e.preventDefault()
          }}
          onInput={(e) => setQuery(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.isComposing) take(query)
          }}
        />
        {linksIn(words).length > 0 ? (
          <button type="button" class="text-button" onClick={() => take(query)}>
            Add
          </button>
        ) : (
          <button type="button" class="text-button" onClick={close}>
            Done
          </button>
        )}
      </div>
      <div class="hits">
        {!on && (
          <div class="empty">
            <p>Getting scripts from TradingView is switched off. You can still paste the code of one.</p>
            <button type="button" class="button quiet" onClick={() => openSettings('scripts')}>
              Open Settings
            </button>
          </div>
        )}
        {linked.length > 0 && words.length < 2 && (
          <ul class="brought" aria-live="polite">
            {linked.map((j) => (
              <Brought key={j.key} job={j} />
            ))}
          </ul>
        )}
        {on && words.length < 2 && linked.length === 0 && (
          <div class="empty">
            <p>
              On TradingView, open an indicator and copy its link with Share. Paste it here and Wickit turns it into an indicator of its own. Several links at once
              work too.
            </p>
            {canPaste && (
              <button type="button" class="button" onClick={() => void paste()}>
                <Icon name="clipboard" size={18} />
                Paste a link
              </button>
            )}
          </div>
        )}
        {on && words.length < 2 && <PopularBlock />}
        {hits.list.length > 0 && (
          <ul class="found" data-old={hits.state === 'busy'}>
            {hits.list.map((s) => (
              <Hit key={s.part} script={s} />
            ))}
          </ul>
        )}
        {hits.state === 'busy' && hits.list.length === 0 && <p class="empty">Searching TradingView</p>}
        {hits.state === 'done' && hits.list.length === 0 && <p class="empty">TradingView has no indicator that matches “{words}”.</p>}
        {hits.state === 'failed' && (
          <div class="empty" role="alert">
            <p>{hits.message}</p>
            <button type="button" class="button" onClick={() => setAttempt(attempt + 1)}>
              Try again
            </button>
          </div>
        )}
      </div>
      <footer class="sheet-foot">
        <button type="button" class="text-button" onClick={writeCode}>
          Paste the code instead
        </button>
      </footer>
    </Modal>
  )
}

const onChart = (id: string | undefined): number => (id ? activeChart.value.indicators.filter((i) => i.kind === id).length : 0)

const short = (link: string): string => link.replace(/^https?:\/\/(www\.)?/, '')

/** A link and what became of it. */
function Brought({ job }: { job: Job }) {
  const { script, state, why } = job
  const count = onChart(script?.id)
  if (script) {
    return (
      <li>
        <button type="button" class="add-row two" onClick={() => void showScript(script.id)}>
          <span>
            <b>{script.name}</b>
            <small>{script.author ? `By ${script.author}` : 'Pasted code'}</small>
          </span>
          <small>{count > 0 && <em>On chart</em>}</small>
          <Icon name="plus" size={16} />
        </button>
      </li>
    )
  }
  return (
    <li class="add-row two still">
      <span>
        <b>{short(job.key)}</b>
        <small class={state === 'failed' ? 'bad' : ''}>{state === 'failed' ? why : state === 'busy' ? 'Getting it from TradingView' : 'Waiting'}</small>
      </span>
      {state === 'failed' && job.passing && (
        <button type="button" class="text-button" onClick={() => void bringIn([job], job.show)}>
          Try again
        </button>
      )}
      {state === 'busy' && <i class="spinner" aria-hidden="true" />}
    </li>
  )
}

/** One result of a search. */
function Hit({ script }: { script: FoundScript }) {
  const { part, name, author, link, open } = script
  const job = jobs.value.find((j) => j.key === part)
  const id = job?.script?.id
  const count = onChart(id)
  const busy = job?.state === 'busy' || job?.state === 'waiting'
  const add = () => {
    if (id) void showScript(id)
    else if (!busy) void bringIn([{ key: part, wanted: { part, author, link } }], 'chart')
  }
  return (
    <li>
      <button type="button" class="add-row two" disabled={!open} onClick={add}>
        <span>
          <b>{name}</b>
          <small class={job?.state === 'failed' ? 'bad' : ''}>
            {job?.state === 'failed' ? job.why : open ? `By ${author}${script.likes ? `, ${likes.format(script.likes)} likes` : ''}` : `By ${author}. Its code is closed.`}
          </small>
        </span>
        <small>{count > 0 && <em>On chart</em>}</small>
        {busy ? <i class="spinner" aria-hidden="true" /> : open && <Icon name="plus" size={16} />}
      </button>
    </li>
  )
}
