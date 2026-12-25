import { gridAnchor, menu } from '../state/ui'
import { GridPicker } from './GridPicker'
import { Modal } from './Modal'

function walk(e: KeyboardEvent): void {
  const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0
  if (!step) return
  e.preventDefault()
  const buttons = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>('button:not(:disabled)')]
  const i = buttons.indexOf(document.activeElement as HTMLButtonElement)
  buttons[(i + step + buttons.length) % buttons.length]?.focus()
}

export function MenuHost() {
  const m = menu.value
  const grid = gridAnchor.value
  if (grid) {
    const close = () => {
      gridAnchor.value = null
    }
    return (
      <Modal class="menu" label="Charts on screen" anchor={grid} close={close}>
        <GridPicker done={close} />
      </Modal>
    )
  }
  if (!m) return null
  const close = () => {
    menu.value = null
  }
  return (
    <Modal class="menu" label={m.label} anchor={m.anchor} close={close}>
      <div class={m.grid ? 'menu-items in-grid' : 'menu-items'} role="menu" onKeyDown={walk}>
        {m.items.map((item) => (
          <button
            type="button"
            role={item.selected === undefined ? 'menuitem' : 'menuitemradio'}
            aria-checked={item.selected}
            class={`menu-item${item.selected ? ' on' : ''}${item.danger ? ' danger' : ''}${item.split ? ' split' : ''}`}
            disabled={item.disabled}
            autofocus={item.selected}
            onClick={() => {
              close()
              item.run()
            }}
          >
            <span>{item.label}</span>
            {item.hint && <small>{item.hint}</small>}
          </button>
        ))}
      </div>
    </Modal>
  )
}
