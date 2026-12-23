import type { ComponentChildren } from 'preact'
import { useEffect, useId, useRef } from 'preact/hooks'

/**
 * A button with a panel in the browser's top layer, so a scrolling toolbar cannot clip it. The
 * browser closes it on Escape or a press outside.
 */
export function Pop(props: {
  label: string
  face: ComponentChildren
  class?: string
  disabled?: boolean
  pressed?: boolean
  /** Opens the panel when this becomes true. */
  open?: boolean
  onClose?: () => void
  children: ComponentChildren | ((close: () => void) => ComponentChildren)
}) {
  const id = useId()
  const button = useRef<HTMLButtonElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  const close = () => panel.current?.hidePopover()

  const position = () => {
    const b = button.current!.getBoundingClientRect()
    const p = panel.current!
    const w = p.offsetWidth
    const h = p.offsetHeight
    const column = button.current!.closest('.draw-bar') !== null
    const x = column ? b.right + 6 : b.left + b.width / 2 - w / 2
    const below = b.bottom + 6
    const y = column ? b.top : below + h > innerHeight - 8 ? b.top - h - 6 : below
    p.style.left = `${Math.max(8, Math.min(innerWidth - w - 8, x))}px`
    // A phone's keyboard covers the lower half of the page.
    const typing = p.querySelector('[data-focus]') && matchMedia('(pointer: coarse)').matches
    p.style.top = typing ? '64px' : `${Math.max(8, Math.min(innerHeight - h - 8, y))}px`
  }

  useEffect(() => {
    if (!props.open || !panel.current || panel.current.matches(':popover-open')) return
    panel.current.showPopover()
  }, [props.open])

  return (
    <>
      <button
        ref={button}
        type="button"
        class={`draw-button ${props.class ?? ''}`}
        title={props.label}
        aria-label={props.label}
        aria-pressed={props.pressed}
        disabled={props.disabled}
        popovertarget={id}
      >
        {props.face}
      </button>
      <div
        ref={panel}
        id={id}
        popover="auto"
        class="draw-pop"
        role="dialog"
        aria-label={props.label}
        onToggle={(e) => {
          if ((e as unknown as ToggleEvent).newState === 'closed') return props.onClose?.()
          position()
          panel.current!.querySelector<HTMLElement>('[data-focus]')?.focus()
        }}
      >
        {typeof props.children === 'function' ? props.children(close) : props.children}
      </div>
    </>
  )
}
