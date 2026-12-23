import { hideToast, toast } from '../state/ui'

export function Toasts() {
  const t = toast.value
  return (
    <div class="toast-area" aria-live="polite">
      {t && (
        <div class="toast" key={t.id}>
          <span>{t.text}</span>
          {t.action && (
            <button
              type="button"
              onClick={() => {
                t.action!.run()
                hideToast()
              }}
            >
              {t.action.label}
            </button>
          )}
        </div>
      )}
    </div>
  )
}
