export interface CrosshairPoint {
  time: number
  /** Null while the pointer is in an indicator pane, where the scale is not a price. */
  price: number | null
  symbol: string
}

export interface CrosshairPeer {
  showCrosshair(point: CrosshairPoint | null): void
}

const peers = new Set<CrosshairPeer>()

export function joinCrosshair(peer: CrosshairPeer): () => void {
  peers.add(peer)
  return () => peers.delete(peer)
}

export function shareCrosshair(from: CrosshairPeer, point: CrosshairPoint | null): void {
  for (const peer of peers) if (peer !== from) peer.showCrosshair(point)
}
