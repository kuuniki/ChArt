type Obj = Record<string, unknown>

const isObj = (x: unknown): x is Obj => typeof x === 'object' && x !== null && !Array.isArray(x)

export function equal(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((x, i) => equal(x, b[i]))
  if (isObj(a) && isObj(b)) {
    const ka = Object.keys(a)
    return ka.length === Object.keys(b).length && ka.every((k) => k in b && equal(a[k], b[k]))
  }
  return false
}

function keyed(list: readonly unknown[]): Map<string, unknown> | null {
  const map = new Map<string, unknown>()
  for (const item of list) {
    const key = typeof item === 'string' ? item : isObj(item) && typeof item['id'] === 'string' ? item['id'] : null
    if (key === null || map.has(key)) return null
    map.set(key, item)
  }
  return map
}

function mergeLists(base: unknown, local: unknown[], remote: unknown[]): unknown[] {
  const b = keyed(Array.isArray(base) ? base : [])
  const l = keyed(local)
  const r = keyed(remote)
  if (!b || !l || !r) return local

  const kept = new Map<string, unknown>()
  for (const key of new Set([...l.keys(), ...r.keys()])) {
    const inL = l.has(key)
    const inR = r.has(key)
    if (inL && inR) kept.set(key, merge3(b.get(key), l.get(key), r.get(key)))
    else {
      const side = inL ? l.get(key) : r.get(key)
      // Missing on one side and unchanged on the other means deleted. A fresh edit beats a delete.
      if (!b.has(key) || !equal(side, b.get(key))) kept.set(key, side)
    }
  }

  const shared = [...l.keys()].filter((k) => b.has(k))
  const before = [...b.keys()].filter((k) => l.has(k))
  const localMoved = !equal(shared, before)
  const [lead, follow] = localMoved ? [[...l.keys()], [...r.keys()]] : [[...r.keys()], [...l.keys()]]
  const order = lead.filter((k) => kept.has(k))
  follow.forEach((key, i) => {
    if (!kept.has(key) || order.includes(key)) return
    let at = 0
    for (let j = i - 1; j >= 0; j--) {
      const found = order.indexOf(follow[j]!)
      if (found >= 0) {
        at = found + 1
        break
      }
    }
    order.splice(at, 0, key)
  })
  return order.map((k) => kept.get(k))
}

/** Three-way merge of JSON. When both sides changed the same field, local wins. */
export function merge3(base: unknown, local: unknown, remote: unknown): unknown {
  if (equal(local, remote) || equal(remote, base)) return local
  if (equal(local, base)) return remote
  if (Array.isArray(local) && Array.isArray(remote)) return mergeLists(base, local, remote)
  if (isObj(local) && isObj(remote)) {
    const b = isObj(base) ? base : {}
    const out: Obj = {}
    for (const key of new Set([...Object.keys(remote), ...Object.keys(local)])) {
      const value = merge3(b[key], local[key], remote[key])
      if (value !== undefined) out[key] = value
    }
    return out
  }
  return local
}
