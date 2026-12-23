import { useEffect, useRef, useState } from 'preact/hooks'
import { api } from '../data/api'
import { codeDrafts, saveCode, scripts } from '../state/scripts'
import { isPhone, overlay, showToast } from '../state/ui'
import { Icon } from '../ui/Icon'
import { Modal } from '../ui/Modal'

/** The code of a script, pasted or to be changed. What was typed stays until it is saved, also when this closes. */
export function CodeSheet({ id }: { id: string | null }) {
  const key = id ?? ''
  const [saved, setSaved] = useState<string | null>(id ? null : '')
  const [text, setText] = useState(codeDrafts.get(key) ?? '')
  const [problem, setProblem] = useState('')
  const [busy, setBusy] = useState(false)
  const area = useRef<HTMLTextAreaElement>(null)
  const name = scripts.value?.find((s) => s.id === id)?.name ?? 'the script'
  const changed = saved !== null && text !== saved
  const close = () => {
    overlay.value = null
  }

  useEffect(() => {
    if (!isPhone.peek()) area.current?.focus()
    if (!id) return
    api
      .script(id)
      .then(({ source }) => {
        setSaved(source)
        setText((now) => now || source)
      })
      .catch((error: unknown) => setProblem(error instanceof Error ? error.message : 'The code did not load.'))
  }, [])

  const write = (value: string) => {
    setText(value)
    setProblem('')
    if (value.trim() && value !== saved) codeDrafts.set(key, value)
    else codeDrafts.delete(key)
  }
  const save = async () => {
    setBusy(true)
    const why = await saveCode(text, id)
    setBusy(false)
    setProblem(why ?? '')
    if (why) return point(area.current, why)
    codeDrafts.delete(key)
    if (id) {
      close()
      showToast(`Saved ${name}`)
    }
  }

  return (
    <Modal class="sheet search code-sheet" label={id ? 'Edit the code' : 'Paste the code'} close={close}>
      <header class="sheet-head">
        <h2>{id ? `Code of ${name}` : 'Paste the code'}</h2>
        <button type="button" class="square" aria-label="Close" title="Close" onClick={close}>
          <Icon name="multiply" />
        </button>
      </header>
      {!id && <p class="fine">For your own scripts and private ones. On TradingView, open the Pine Editor, select everything and copy it.</p>}
      <textarea
        ref={area}
        spellcheck={false}
        autocomplete="off"
        autocapitalize="off"
        autocorrect="off"
        wrap="off"
        placeholder={id ? 'Loading the code' : '//@version=6\nindicator("My indicator")\nplot(close)'}
        aria-label="Pine Script code"
        disabled={saved === null}
        value={text}
        onInput={(e) => write(e.currentTarget.value)}
      />
      {problem && (
        <p class="code-problem" role="alert">
          <Icon name="warning" size={18} />
          {problem}
        </p>
      )}
      <footer class="sheet-foot">
        {id && (
          <button type="button" class="text-button" disabled={!changed} onClick={() => write(saved ?? '')}>
            Undo changes
          </button>
        )}
        <button type="button" class="button" disabled={busy || !text.trim() || (id !== null && !changed)} onClick={() => void save()}>
          {busy ? 'Checking' : id ? 'Save' : 'Add to chart'}
        </button>
      </footer>
    </Modal>
  )
}

/** Selects the line that a message names. */
function point(area: HTMLTextAreaElement | null, message: string): void {
  const line = Number(/\bline (\d+)/i.exec(message)?.[1])
  if (!area || !line || isPhone.peek()) return
  const lines = area.value.split('\n')
  const start = lines.slice(0, line - 1).reduce((sum, l) => sum + l.length + 1, 0)
  area.focus()
  area.setSelectionRange(start, start + (lines[line - 1]?.length ?? 0))
  area.scrollTop = Math.max(0, (area.scrollHeight / lines.length) * (line - 4))
}
