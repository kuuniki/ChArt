export const ICON_NAMES = [
  'bookmark-tabs',
  'chart-increasing',
  'cross-mark',
  'down-arrow',
  'fast-forward-button',
  'gear',
  'link',
  'magnifying-glass-tilted-left',
  'multiply',
  'plus',
  'star',
  'up-arrow',
  'warning',
] as const

export type IconName = (typeof ICON_NAMES)[number]
