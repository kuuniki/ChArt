import { SWATCHES } from '../indicators/config'

const strength = (color: string): number => (color.length > 7 ? parseInt(color.slice(7, 9), 16) / 255 : 1)
const withStrength = (color: string, share: number): string =>
  share >= 1
    ? color.slice(0, 7)
    : color.slice(0, 7) +
      Math.round(share * 255)
        .toString(16)
        .padStart(2, '0')

/** The palette, any other color, and for colors that can be seen through how strong they are. */
export function ColorChoice({ label, value, clear, set }: { label: string; value: string; clear?: boolean; set: (color: string) => void }) {
  const plain = value.slice(0, 7).toLowerCase()
  const share = strength(value)
  const pick = (color: string) => set(withStrength(color, share))
  return (
    <>
      <div class="swatches" role="radiogroup" aria-label={label}>
        {SWATCHES.map((c) => (
          <button type="button" role="radio" key={c} aria-checked={c === plain} aria-label={c} style={{ background: c }} onClick={() => pick(c)} />
        ))}
        <label class="own-color" title="Any colour">
          <input type="color" value={plain} aria-label="Any colour" onInput={(e) => pick(e.currentTarget.value)} />
        </label>
      </div>
      {(clear || share < 1) && (
        <label class="strength">
          <span>Strength</span>
          <input
            type="range"
            min={0}
            max={100}
            step={5}
            value={Math.round(share * 100)}
            style={{ '--ink': plain }}
            onInput={(e) => set(withStrength(value, Number(e.currentTarget.value) / 100))}
          />
          <output>{Math.round(share * 100)}%</output>
        </label>
      )}
    </>
  )
}
