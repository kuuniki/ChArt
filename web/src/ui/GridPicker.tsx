import { gridCount, gridName, GRIDS, type GridId } from '../lib/workspace'
import { layout, setGrid } from '../state/app'

export function GridThumb({ grid, at = -1 }: { grid: GridId; at?: number }) {
  return (
    <span class="thumb" data-grid={grid} aria-hidden="true">
      {Array.from({ length: gridCount(grid) }, (_, i) => (
        <i key={i} class={i === at ? 'at' : ''} />
      ))}
    </span>
  )
}

export function GridPicker({ done }: { done?: () => void }) {
  const current = layout.value.grid
  return (
    <div class="grid-picker" role="radiogroup" aria-label="Charts on screen">
      {GRIDS.map((g) => (
        <button
          type="button"
          role="radio"
          key={g}
          aria-checked={g === current}
          aria-label={gridName(g)}
          title={gridName(g)}
          class={g === current ? 'on' : ''}
          onClick={() => {
            setGrid(g)
            done?.()
          }}
        >
          <GridThumb grid={g} />
          <span>{gridCount(g)}</span>
        </button>
      ))}
    </div>
  )
}
