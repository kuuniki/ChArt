import '@fontsource-variable/atkinson-hyperlegible-next/wght.css'
import './styles/tokens.css'
import './styles/app.css'
import './draw/draw.css'
import './alerts/alerts.css'
import './account/account.css'
import { render } from 'preact'
import { readySound } from './alerts/sound'
import { App } from './app'

readySound()

// Canvas text does not repaint when a font arrives late, so give the font a moment first.
const font = document.fonts.load("14px 'Atkinson Hyperlegible Next Variable'").catch(() => [])
const limit = new Promise((resolve) => setTimeout(resolve, 1200))

void Promise.race([font, limit]).then(() => render(<App />, document.getElementById('app')!))

if (import.meta.env.PROD && 'serviceWorker' in navigator) {
  void navigator.serviceWorker.register('/sw.js').catch(() => {})
}
