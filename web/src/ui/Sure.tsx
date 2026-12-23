/** Asks once more, in place. */
export function Sure({ text, action, yes, no, busy, harmless }: { text: string; action: string; yes: () => void; no: () => void; busy: boolean; harmless?: boolean }) {
  return (
    <div class="keys-ask" role="group">
      <p>{text}</p>
      <div class="keys-actions">
        <button type="button" class="button quiet" onClick={no}>
          Cancel
        </button>
        <button type="button" class={harmless ? 'button' : 'button danger'} disabled={busy} onClick={yes}>
          {action}
        </button>
      </div>
    </div>
  )
}
