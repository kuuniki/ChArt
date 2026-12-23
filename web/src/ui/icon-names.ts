export const ICON_NAMES = [
  'bar-chart',
  'bookmark-tabs',
  'chart-increasing',
  'cross-mark',
  'down-arrow',
  'eye',
  'fast-forward-button',
  'gear',
  'link',
  'magnifying-glass-tilted-left',
  'multiply',
  'plus',
  'star',
  'up-arrow',
  'warning',
  'wastebasket',
] as const

export type IconName = (typeof ICON_NAMES)[number]
