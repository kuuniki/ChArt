import { useEffect, useState } from 'preact/hooks'
import { formatWhen } from '../lib/format'
import { prefs } from '../state/app'
import { showToast } from '../state/ui'
import type { OneTimeCode } from './types'

/** What comes after # stays in the browser: no server and no log sees it. */
export const linkFor = (code: string): string => `${location.origin}/#code=${code.replaceAll('-', '')}`

/** The code in the address, which is taken out of it. */
export function takeCode(): string {
  const code = new URLSearchParams(location.hash.slice(1)).get('code') ?? ''
  if (location.hash) history.replaceState(null, '', location.pathname + location.search)
  return code
}

export async function copy(text: string, what: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text)
    showToast(`${what} copied`)
  } catch {
    showToast('This browser did not copy it. Select the text and copy it yourself.')
  }
}

function Qr({ text }: { text: string }) {
  const [found, setFound] = useState<{ size: number; path: string } | null>(null)
  useEffect(() => {
    void import('uqr').then(
      ({ encode }) => {
        const { size, data } = encode(text, { ecc: 'M', border: 3 })
        const path = data.map((row, y) => row.map((on, x) => (on ? `M${x} ${y}h1v1h-1z` : '')).join('')).join('')
        setFound({ size, path })
      },
      () => {},
    )
  }, [text])
  return (
    <svg class="qr" viewBox={`0 0 ${found?.size ?? 1} ${found?.size ?? 1}`} role="img" aria-label="QR code with the link" shape-rendering="crispEdges">
      <path d={found?.path ?? ''} />
    </svg>
  )
}

/** A code to hand over: to another device of one's own, or to someone else. */
export function CodeCard({ made, qr, children }: { made: OneTimeCode; qr?: boolean; children: string }) {
  const link = linkFor(made.code)
  return (
    <div class="code-card" data-qr={qr === true}>
      {qr && <Qr text={link} />}
      <div>
        <p>{children}</p>
        <output class="big-code">{made.code}</output>
        <p class="fine">{made.ends ? `Works once, until ${formatWhen(made.ends, prefs.value.zone)}.` : 'Works once.'}</p>
        <div class="keys-actions">
          <button type="button" class="button quiet" onClick={() => void copy(link, 'Link')}>
            Copy link
          </button>
          <button type="button" class="button quiet" onClick={() => void copy(made.code, 'Code')}>
            Copy code
          </button>
        </div>
      </div>
    </div>
  )
}
