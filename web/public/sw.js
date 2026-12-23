// Keeps the app shell so it opens without a connection. Prices, saved state and logins are never stored.
const CACHE = 'wickit-shell-1'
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

// Notifications. iPhones show these messages by themselves and never run this part.

/** A message must always end in a notification, or the browser takes the permission away. */
function readPush(event) {
  let sent = {}
  try {
    sent = event.data?.json()?.notification ?? {}
  } catch {
    // Shown with the words below.
  }
  const text = (value, otherwise) => (typeof value === 'string' && value.trim() ? value : otherwise)
  return {
    title: text(sent.title, 'Wickit alert'),
    options: {
      body: text(sent.body, 'Open Wickit to see it.'),
      // A repeat has the same tag and replaces the first one without another sound.
      tag: text(sent.tag, 'wickit'),
      icon: '/icon-192.png',
      data: { url: ownAddress(sent.navigate) },
    },
  }
}

function ownAddress(url) {
  try {
    const target = new URL(url ?? '/', location.origin)
    if (target.origin === location.origin) return target.pathname + target.search
  } catch {
    // Not an address.
  }
  return '/'
}

self.addEventListener('push', (event) => {
  const { title, options } = readPush(event)
  event.waitUntil(self.registration.showNotification(title, options))
})

/** An open window is used again and changes the chart itself, so nothing in it is lost. */
async function openApp(url) {
  const pages = await self.clients.matchAll({ type: 'window', includeUncontrolled: true })
  const page = pages.find((p) => p.visibilityState === 'visible') ?? pages[0]
  if (page) {
    try {
      const focused = await page.focus()
      focused.postMessage({ type: 'wickit-open', url })
      return
    } catch {
      // The window is gone, or may not come to the front.
    }
  }
  await self.clients.openWindow(url)
}

self.addEventListener('notificationclick', (event) => {
  event.notification.close()
  event.waitUntil(openApp(ownAddress(event.notification.data?.url)))
})

/** The browser gave this device a new address by itself. Without this, alerts would stop silently. */
async function renew(event) {
  let fresh = event.newSubscription
  if (!fresh) {
    const { publicKey } = await (await fetch('/api/push')).json()
    fresh = await self.registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: publicKey })
  }
  await fetch('/api/push/devices', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ subscription: fresh.toJSON(), old: event.oldSubscription?.endpoint }),
  })
}

self.addEventListener('pushsubscriptionchange', (event) => event.waitUntil(renew(event)))
