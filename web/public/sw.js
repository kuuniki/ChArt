// Keeps the app shell so it opens without a connection. Prices, saved state and logins are never stored.
const CACHE = 'wickline-shell-1'
const SHELL = ['/', '/manifest.webmanifest', '/icon.svg', '/icon-192.png']

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(CACHE)
      .then((cache) => cache.addAll(SHELL))
      .then(() => self.skipWaiting()),
  )
})

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== CACHE).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  )
})

async function save(request, response) {
  if (response.ok && response.type === 'basic') {
    const cache = await caches.open(CACHE)
    await cache.put(request, response.clone())
  }
  return response
}

/** Hashed files from builds the current page no longer mentions. */
async function prune(html) {
  const cache = await caches.open(CACHE)
  const script = /\/assets\/index-[^"]+\.js/.exec(html)?.[0]
  if (!script || (await cache.match(script))) return
  for (const request of await cache.keys()) {
    if (new URL(request.url).pathname.startsWith('/assets/')) await cache.delete(request)
  }
}

self.addEventListener('fetch', (event) => {
  const { request } = event
  const url = new URL(request.url)
  if (request.method !== 'GET' || url.origin !== location.origin) return
  if (request.mode === 'navigate') {
    if (url.pathname !== '/') return
    event.respondWith(
      fetch(request)
        .then(async (response) => {
          if (response.ok) await prune(await response.clone().text())
          return save('/', response)
        })
        .catch(async () => (await caches.match('/')) ?? Response.error()),
    )
  } else if (url.pathname.startsWith('/assets/')) {
    event.respondWith(
      caches.match(request).then((hit) => hit ?? fetch(request).then((response) => save(request, response))),
    )
  }
})
