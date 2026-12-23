import { useEffect, useState } from 'preact/hooks'
import { overlay, showToast } from '../state/ui'
import { Icon } from '../ui/Icon'
import { Modal } from '../ui/Modal'

/** A picture that is ready to be shared, copied or saved. */
export function PictureSheet({ blob, name }: { blob: Blob; name: string }) {
  const [url, setUrl] = useState('')
  const file = new File([blob], name, { type: 'image/png' })
  const shares = navigator.canShare?.({ files: [file] }) ?? false
  const copies = typeof ClipboardItem !== 'undefined' && !!navigator.clipboard?.write
  const close = () => {
    overlay.value = null
  }
  useEffect(() => {
    const made = URL.createObjectURL(blob)
    setUrl(made)
    return () => URL.revokeObjectURL(made)
  }, [blob])
  return (
    <Modal class="sheet picture-sheet" label="Picture of the chart" close={close}>
      <header class="sheet-head">
        <h2>Picture</h2>
        <button type="button" class="square" aria-label="Close" title="Close" onClick={close}>
          <Icon name="multiply" />
        </button>
      </header>
      <div class="picture">{url && <img src={url} alt="The chart as it is on the screen" />}</div>
      <div class="picture-actions">
        {shares && (
          <button
            type="button"
            class="button"
            // Closing the system's own sheet is not a failure.
            onClick={() => void navigator.share({ files: [file] }).then(close, (e: Error) => e.name !== 'AbortError' && showToast('Sharing did not work.'))}
          >
            Share
          </button>
        )}
        {copies && (
          <button
            type="button"
            class={shares ? 'button quiet' : 'button'}
            onClick={() =>
              void navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]).then(
                () => showToast('Copied. Paste it anywhere.'),
                () => showToast('This browser does not let Wickit copy pictures. Save it instead.'),
              )
            }
          >
            Copy
          </button>
        )}
        <a class="button quiet" href={url} download={name}>
          Save
        </a>
      </div>
    </Modal>
  )
}
