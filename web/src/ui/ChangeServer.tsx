import { changeServer, inIphoneApp } from '../lib/shell'

/** For the screens without Settings: in the iPhone app, the way to another server. */
export function ChangeServer() {
  if (!inIphoneApp()) return null
  return (
    <button type="button" class="text-button" onClick={changeServer}>
      Change server address
    </button>
  )
}
