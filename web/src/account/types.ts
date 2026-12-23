export interface Me {
  id: number
  name: string
  owner: boolean
  /** False where nobody has to sign in. */
  session: boolean
}

/** What the server says to someone who is not signed in. */
export interface Stranger {
  /** Who Tailscale says this is, when that is enough to get in. */
  vouched: string | null
  /** Nobody owns this Wickit yet. */
  fresh: boolean
}

export interface PasskeyInfo {
  id: string
  name: string
  host: string
  made: number
  used: number | null
}

export interface SessionInfo {
  id: string
  name: string
  way: 'passkey' | 'tailscale' | 'device' | 'recovery' | 'invitation'
  made: number
  seen: number
  here: boolean
}

export interface Person {
  id: number
  name: string
  made: number
  passkeys: number
  seen: number | null
}

export interface Invite {
  id: string
  name: string
  made: number
  ends: number
}

export interface Account {
  id: number
  name: string
  owner: boolean
  tailscale: { login: string; direct: boolean } | null
  passkeys: PasskeyInfo[]
  sessions: SessionInfo[]
  /** When the recovery code was made. */
  recovery: number | null
  people?: Person[]
  invites?: Invite[]
}

export interface OneTimeCode {
  code: string
  ends: number | null
}
