import { inIphoneApp } from '../lib/shell'

/** Passkeys as the browser gives them, and as text for the server. Password managers may stand in for the browser. */

export interface SignInQuestion {
  challenge: string
  rpId: string
  userVerification: UserVerificationRequirement
  timeout: number
}

export interface NewPasskeyQuestion {
  challenge: string
  rp: { id: string; name: string }
  user: { id: string; name: string; displayName: string }
  pubKeyCredParams: PublicKeyCredentialParameters[]
  excludeCredentials: { type: 'public-key'; id: string }[]
  authenticatorSelection: AuthenticatorSelectionCriteria
  attestation: AttestationConveyancePreference
  timeout: number
}

export interface SignInAnswer {
  id: string
  clientData: string
  data: string
  signature: string
  user?: string
}

export interface NewPasskeyAnswer {
  clientData: string
  attestation: string
}

export function toText(bytes: ArrayBuffer): string {
  let text = ''
  for (const b of new Uint8Array(bytes)) text += String.fromCharCode(b)
  return btoa(text).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')
}

export function toBytes(text: string): Uint8Array<ArrayBuffer> {
  const plain = atob(text.replaceAll('-', '+').replaceAll('_', '/'))
  return Uint8Array.from(plain, (c) => c.charCodeAt(0))
}

/** Why passkeys do not work here, or null when they do. */
export function noPasskeys(): string | null {
  // Apple lets an app use passkeys only for a public address that vouches for it, which a tailnet one cannot.
  if (inIphoneApp()) return 'Passkeys do not work in the iPhone app. Use Safari for those.'
  if (!isSecureContext) return 'Passkeys need the address that starts with https.'
  if (typeof PublicKeyCredential === 'undefined' || !navigator.credentials) return 'This browser has no passkeys.'
  return null
}

/** What went wrong, in words. Browsers do not say why someone's passkey was not used. */
function plainly(error: unknown, making: boolean): Error {
  const name = error instanceof DOMException || error instanceof Error ? error.name : ''
  if (name === 'InvalidStateError') return new Error('There is already a passkey for this account here.')
  if (name === 'NotAllowedError' || name === 'AbortError')
    return new Error(making ? 'No passkey was made. Try again when you are ready.' : 'No passkey was used. Try again, or use a code.')
  if (name === 'SecurityError') return new Error('Passkeys do not work at this address.')
  if (name === 'NotSupportedError') return new Error('This device cannot make a passkey for Wickit.')
  return new Error('The passkey did not work. Try again.')
}

/** Call it straight from a tap. */
export async function usePasskey(q: SignInQuestion): Promise<SignInAnswer> {
  let found: PublicKeyCredential | null
  try {
    found = (await navigator.credentials.get({ publicKey: { ...q, challenge: toBytes(q.challenge) } })) as PublicKeyCredential | null
  } catch (error) {
    throw plainly(error, false)
  }
  if (!found) throw plainly(null, false)
  const said = found.response as AuthenticatorAssertionResponse
  return {
    id: toText(found.rawId),
    clientData: toText(said.clientDataJSON),
    data: toText(said.authenticatorData),
    signature: toText(said.signature),
    ...(said.userHandle ? { user: toText(said.userHandle) } : {}),
  }
}

export async function makePasskey(q: NewPasskeyQuestion): Promise<NewPasskeyAnswer> {
  let made: PublicKeyCredential | null
  try {
    made = (await navigator.credentials.create({
      publicKey: {
        ...q,
        challenge: toBytes(q.challenge),
        user: { ...q.user, id: toBytes(q.user.id) },
        excludeCredentials: q.excludeCredentials.map((c) => ({ ...c, id: toBytes(c.id) })),
      },
    })) as PublicKeyCredential | null
  } catch (error) {
    throw plainly(error, true)
  }
  if (!made) throw plainly(null, true)
  const said = made.response as AuthenticatorAttestationResponse
  return { clientData: toText(said.clientDataJSON), attestation: toText(said.attestationObject) }
}
