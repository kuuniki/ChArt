import { device, toggleSide } from '../state/app'
import { isPhone } from '../state/ui'
import { Glyph } from './Icon'

/** In the head of the side panel: shuts it, so the charts get the width. The phone has tabs instead. */
export function HidePanel() {
  if (isPhone.value) return null
  return (
    <button type="button" class="square rail-hide" title="Hide this panel, or press [" aria-label="Hide this panel" onClick={() => toggleSide(device.peek().side)}>
      <Glyph shape="chevron" />
    </button>
  )
}
