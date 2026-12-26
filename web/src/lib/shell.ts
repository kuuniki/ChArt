/** The iPhone app (ios/) is a plain web view around this page. It says so in the browser's name. */
export const inIphoneApp = (userAgent: string = globalThis.navigator?.userAgent ?? ''): boolean => userAgent.includes('WickitApp/')

type Shell = { webkit?: { messageHandlers?: { wickit?: { postMessage(message: { type: 'server' }): void } } } }

/** Shows the app's own screen for the server's address. */
export function changeServer(): void {
  ;(window as Shell).webkit?.messageHandlers?.wickit?.postMessage({ type: 'server' })
}
