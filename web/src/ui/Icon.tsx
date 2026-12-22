import icons from 'virtual:fluent-icons'
import type { IconName } from './icon-names'

export function Icon({ name, size = 20 }: { name: IconName; size?: number }) {
  return (
    <svg
      class="icon"
      viewBox="0 0 32 32"
      width={size}
      height={size}
      aria-hidden="true"
      dangerouslySetInnerHTML={{ __html: icons[name] ?? '' }}
    />
  )
}

/** Window controls have no emoji equivalent, so these few are plain strokes. */
export function Glyph({ shape }: { shape: 'expand' | 'shrink' | 'chevron' | 'grip' | 'more' | 'rail' }) {
  const paths = {
    expand: 'M2.5 6V2.5H6M10 2.5h3.5V6M13.5 10v3.5H10M6 13.5H2.5V10',
    shrink: 'M6 2.5V6H2.5M13.5 6H10V2.5M10 13.5V10h3.5M2.5 10H6v3.5',
    chevron: 'M4 6.5 8 10.5l4-4',
    grip: 'M3 5.5h10M3 10.5h10',
    more: 'M3.5 8h.01M8 8h.01M12.5 8h.01',
    rail: 'M2.5 3.5h11v9h-11zM6.5 3.5v9',
  }
  return (
    <svg class={`glyph glyph-${shape}`} viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
      <path d={paths[shape]} />
    </svg>
  )
}

export function Mark({ size = 24 }: { size?: number }) {
  return (
    <svg viewBox="0 0 32 32" width={size} height={size} aria-hidden="true">
      <path d="M16 2.5v7" stroke="#e8b84a" stroke-width="2.5" stroke-linecap="round" />
      <rect x="9" y="9" width="14" height="16" rx="2" fill="#ece6ee" />
      <path d="M16 25v4.5" stroke="#ece6ee" stroke-width="2.5" stroke-linecap="round" />
    </svg>
  )
}
