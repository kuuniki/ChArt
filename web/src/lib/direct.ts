/**
 * True in the preview on Cloudflare (`VITE_MODE_DIRECT=1`), where the page does what else the server does.
 * Written with a dot, so that Vite replaces it and each build drops the half that it does not use.
 */
export const DIRECT = import.meta.env.VITE_MODE_DIRECT === '1'

/** What to say where the preview ends. */
export const NO_ALERTS = 'This preview only runs while it is open. Once Wickit runs on your NAS, alerts keep watch there, also when your devices are off.'
