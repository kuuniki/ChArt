/// <reference types="vite/client" />
/** When this version was built, in seconds. */
declare const __BUILT__: number
declare module 'virtual:fluent-icons' {
  const icons: Record<string, string>
  export default icons
}
interface ImportMetaEnv {
  /** Set to 1 for the preview on Cloudflare, which has no server. */
  readonly VITE_MODE_DIRECT?: string
}
