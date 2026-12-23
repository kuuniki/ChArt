import type { Setting } from '../indicators/config'

/** What the server stores and checks. Mirrors `crates/alerts/src/model.rs`. */
export type Operand =
  | { type: 'price'; field?: string }
  | { type: 'level'; value: number }
  | { type: 'indicator'; id: string; params: Record<string, Setting>; output: string; label: string }
  | { type: 'drawing'; id: string; label: string; log: boolean }

export type Condition =
  | { type: 'cross'; direction: 'any' | 'up' | 'down'; left: Operand; right: Operand }
  | { type: 'compare'; op: 'above' | 'below'; left: Operand; right: Operand }
  /** A signal of an indicator. `right` says nothing and is 0. */
  | { type: 'compare'; op: 'appears'; left: Operand; right: Operand }

export interface Alert {
  id: string
  name: string
  ticker: string
  symbol: string
  tf: string
  condition: Condition
  check: 'barClose' | 'intrabar'
  repeat: { type: 'once' } | { type: 'oncePerBar' } | { type: 'every'; cooldownSecs: number }
  expiresAt: number | null
  message: string
}

export interface AlertView extends Alert {
  status: 'active' | 'paused' | 'triggered' | 'expired'
  firedCount: number
  lastFiredAt: number | null
  /** Why it is not being checked right now. */
  problem?: string
}

export interface Firing {
  id: string
  alertId: string
  series: { symbol: string; tf: string }
  title: string
  body: string
  eventAt: number
  late: boolean
}

export interface PushDevice {
  id: string
  name: string
  made: number
  sent: number | null
  problem: string | null
}
