import { infoOf, providerName, providerOf } from '../data/market'
import { formatStamp, symbolParts } from '../lib/format'
import { tfName } from '../lib/timeframe'
import { activeChart, prefs } from '../state/app'
import { activeController } from '../state/charts'
import { replay } from '../state/replay'
import { overlay, showToast } from '../state/ui'

/** Makes an image of the active chart as it is now and offers to share, copy or save it. */
export async function takePicture(): Promise<void> {
  const ctl = activeController.peek()
  if (!ctl) return
  const { symbol, tf } = activeChart.peek()
  const { base, quote } = symbolParts(symbol, infoOf(symbol).peek() ?? undefined)
  const at = replay.peek()?.until ?? Date.now() / 1000
  const canvas = ctl.picture({
    name: quote ? `${base}/${quote}` : base,
    about: `${tfName(tf)}, ${providerName(providerOf(symbol))}`,
    when: formatStamp(at, prefs.peek().zone, false),
  })
  const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, 'image/png'))
  if (!blob) return showToast('The picture could not be made.')
  const day = new Date(at * 1000).toISOString().slice(0, 10)
  overlay.value = { kind: 'picture', blob, name: `${base}${quote}-${tf}-${day}.png` }
}
