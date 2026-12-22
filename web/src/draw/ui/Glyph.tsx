import type { Kind, LineLook } from '../types'
import { FLUENT } from './fluent'

export type FluentName = keyof typeof FLUENT

export function Fluent({ name, size = 20 }: { name: FluentName; size?: number }) {
  return (
    <svg
      viewBox="0 0 32 32"
      width={size}
      height={size}
      aria-hidden="true"
      dangerouslySetInnerHTML={{ __html: FLUENT[name] }}
    />
  )
}

/** Line drawings on a 20 px grid for tools no emoji depicts. `o` marks where the points go. */
const PATHS: Record<string, { d: string; o?: [number, number][]; faint?: string }> = {
  cursor: { d: 'M5 3l10.5 6.2-4.7 1.2-2.4 4.4z' },
  trend: { d: 'M5.2 14.8l9.6-9.6', o: [[4, 16], [16, 4]] },
  ray: { d: 'M5.2 14.8l5.1-5.1M12.4 7.6L18 2', o: [[4, 16], [11.4, 8.6]] },
  extended: { d: 'M2 18l3.6-3.6M7.9 12.1l4.2-4.2M14.4 5.6L18 2', o: [[6.8, 13.2], [13.2, 6.8]] },
  hline: { d: 'M2 10h6.4M11.6 10H18', o: [[10, 10]] },
  hray: { d: 'M5.6 10H18', o: [[4, 10]] },
  vline: { d: 'M10 2v6.4M10 11.6V18', o: [[10, 10]] },
  channel: { d: 'M2.5 11.5l11-8M6.5 17.5l11-8', faint: 'M4.5 14.5l11-8' },
  rect: { d: 'M5.6 4.5h9.9v9.9M14.4 15.5H4.5V5.6', o: [[4.5, 4.5], [15.5, 15.5]] },
  fib: { d: 'M2.5 4h15M2.5 8.6h15M2.5 12h15M2.5 16h15', faint: 'M4 16L16 4' },
  fibext: { d: 'M10 3h7.5M10 7h7.5M10 11h7.5', faint: 'M2.5 17l5-9 3.5 6' },
  arrow: { d: 'M4 16L16 4M9 4h7v7' },
  undo: { d: 'M7 4L3.5 7.5 7 11M3.5 7.5h8a4.5 4.5 0 010 9H8' },
  redo: { d: 'M13 4l3.5 3.5L13 11M16.5 7.5h-8a4.5 4.5 0 000 9H12' },
  copy: { d: 'M7.5 7.5h9v9h-9zM12.5 7.5v-4h-9v9h4' },
  check: { d: 'M4 10.5l4 4 8-9' },
}

export function Line({ name }: { name: string }) {
  const g = PATHS[name]
  if (!g) return null
  return (
    <svg class="draw-glyph" viewBox="0 0 20 20" width="20" height="20" aria-hidden="true">
      {g.faint && <path d={g.faint} opacity="0.5" />}
      <path d={g.d} />
      {g.o?.map(([cx, cy]) => <circle cx={cx} cy={cy} r="1.6" />)}
    </svg>
  )
}

export function ToolIcon({ kind }: { kind: Kind | null }) {
  if (kind === 'measure') return <Fluent name="straight-ruler" />
  if (kind === 'text') return <Fluent name="input-latin-letters" />
  if (kind === 'brush') return <Fluent name="paintbrush" />
  if (kind === 'long' || kind === 'short') {
    const [top, bottom] = kind === 'long' ? ['#7cc36a', '#e5657a'] : ['#e5657a', '#7cc36a']
    const split = kind === 'long' ? 11 : 7
    return (
      <svg viewBox="0 0 20 20" width="20" height="20" aria-hidden="true">
        <rect x="3" y="2.5" width="14" height={split - 2.5} rx="1" fill={top} />
        <rect x="3" y={split + 1.5} width="14" height={16 - split} rx="1" fill={bottom} />
      </svg>
    )
  }
  return <Line name={kind ?? 'cursor'} />
}

export function Stroke({ width, look }: { width: number; look: LineLook }) {
  const dash = look === 'dashed' ? `${4 + width} ${3 + width}` : look === 'dotted' ? `${width} ${width + 2}` : undefined
  return (
    <svg class="draw-glyph" viewBox="0 0 24 20" width="24" height="20" aria-hidden="true">
      <path d="M2 10h20" style={{ strokeWidth: width, strokeLinecap: 'butt' }} stroke-dasharray={dash} />
    </svg>
  )
}
