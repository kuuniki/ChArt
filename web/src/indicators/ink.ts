/** Colors as the engine gives them: 0xRRGGBBAA in one number. */
const known = new Map<number, string>()

export function css(packed: number): string {
  let made = known.get(packed)
  if (!made) {
    // Scripts with gradients can make thousands.
    if (known.size > 4000) known.clear()
    known.set(packed, (made = '#' + packed.toString(16).padStart(8, '0')))
  }
  return made
}

/** Null where nothing would be seen. */
export const seen = (packed: number): string | null => (Number.isNaN(packed) || !(packed & 0xff) ? null : css(packed))

/** The same color, `share` times as strong. */
export function weaker(color: string, share: number): string {
  const alpha = color.length > 7 ? parseInt(color.slice(7, 9), 16) : 255
  return (
    color.slice(0, 7) +
    Math.round(alpha * share)
      .toString(16)
      .padStart(2, '0')
  )
}

const light = new Map<string, string>()

/** The same color for small text on the dark chart: lighter when it would hardly be seen. */
export function readable(color: string): string {
  let made = light.get(color)
  if (!made) {
    if (light.size > 4000) light.clear()
    let rgb = [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16))
    for (let step = 0; step < 8 && rgb[0]! * 0.299 + rgb[1]! * 0.587 + rgb[2]! * 0.114 < 105; step++) rgb = rgb.map((v) => v + (255 - v) * 0.15)
    light.set(color, (made = '#' + rgb.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('')))
  }
  return made
}

/** Black or white, whichever can be read on it. */
export function onto(color: string): string {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16)) as [number, number, number]
  return r * 0.299 + g * 0.587 + b * 0.114 > 150 ? '#1b1820' : '#ffffff'
}

const FONT = "'Atkinson Hyperlegible Next Variable', sans-serif"
export const font = (px: number, strong = false): string => `${strong ? '600 ' : ''}${px}px ${FONT}`
