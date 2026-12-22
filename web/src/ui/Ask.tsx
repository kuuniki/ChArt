import { useLayoutEffect, useRef, useState } from 'preact/hooks'
import { overlay, type Overlay } from '../state/ui'
import { Modal } from './Modal'

export function Ask({ ask }: { ask: Extract<Overlay, { kind: 'ask' }> }) {
  const [text, setText] = useState(ask.value)
  const input = useRef<HTMLInputElement>(null)
  const close = () => {
    overlay.value = null
  }
  useLayoutEffect(() => input.current?.select(), [])
  return (
    <Modal class="sheet ask" label={ask.title} close={close}>
      <form
        onSubmit={(e) => {
          e.preventDefault()
          const name = text.trim()
          if (!name) return
          close()
          ask.done(name)
        }}
      >
        <h2>{ask.title}</h2>
        <label>
          <span>{ask.label}</span>
          <input ref={input} type="text" maxLength={60} autocomplete="off" value={text} onInput={(e) => setText(e.currentTarget.value)} />
        </label>
        <div class="ask-actions">
          <button type="button" class="button quiet" onClick={close}>
            Cancel
          </button>
          <button type="submit" class="button" disabled={!text.trim()}>
            {ask.action}
          </button>
        </div>
      </form>
    </Modal>
  )
}
