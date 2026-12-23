import type { ComponentChildren } from 'preact'
import { useLayoutEffect, useRef } from 'preact/hooks'
import { isPhone, modals, type Anchor } from '../state/ui'
import { Toasts } from './Toasts'

interface Props {
  class: string
  label: string
  /** Placed next to this element on a wide screen, as a sheet at the bottom on a phone. */
  anchor?: Anchor
  close: () => void
  children: ComponentChildren
}

export function Modal({ class: name, label, anchor, close, children }: Props) {
  const ref = useRef<HTMLDialogElement>(null)
  const pressedOutside = useRef(false)
  const outside = (e: MouseEvent): boolean => {
    if (e.target !== ref.current) return false
    const box = ref.current!.getBoundingClientRect()
    return e.clientX < box.left || e.clientX > box.right || e.clientY < box.top || e.clientY > box.bottom
  }
  useLayoutEffect(() => {
    const el = ref.current!
    const before = document.activeElement
    el.showModal()
    modals.value = [...modals.peek(), ref]
    if (anchor && !isPhone.peek()) {
      const a = anchor.getBoundingClientRect()
      const w = el.offsetWidth
      const h = el.offsetHeight
      const below = a.bottom + 6 + h <= innerHeight - 8
      el.style.left = `${Math.max(8, Math.min(a.left, innerWidth - w - 8))}px`
      el.style.top = `${below ? a.bottom + 6 : Math.max(8, a.top - h - 6)}px`
    }
    return () => {
      modals.value = modals.peek().filter((m) => m !== ref)
      if (before instanceof HTMLElement && before.isConnected) before.focus({ preventScroll: true })
    }
  }, [])
  return (
    <dialog
      ref={ref}
      class={`${name}${anchor ? ' anchored' : ''}`}
      aria-label={label}
      onCancel={(e) => {
        e.preventDefault()
        close()
      }}
      onPointerDown={(e) => {
        pressedOutside.current = outside(e)
      }}
      onClick={(e) => {
        // Both ends must be outside, so selecting text and letting go past the edge does not close it.
        if (pressedOutside.current && outside(e)) close()
      }}
    >
      {children}
      {modals.value.at(-1) === ref && <Toasts />}
    </dialog>
  )
}
