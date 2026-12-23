import { afterEach, describe, expect, it, vi } from 'vitest'
import { makePasskey, toBytes, toText, usePasskey, type NewPasskeyQuestion } from '../src/data/passkey'

const bytes = (...list: number[]): ArrayBuffer => Uint8Array.from(list).buffer

describe('passkeys', () => {
  afterEach(() => vi.unstubAllGlobals())

  it('turns bytes into text and back', () => {
    const all = Uint8Array.from({ length: 256 }, (_, i) => i)
    const text = toText(all.buffer)
    expect(text).toMatch(/^[\w-]+$/)
    expect(toBytes(text)).toEqual(all)
    expect(toText(bytes(0xfb, 0xff))).toBe('-_8')
  })

  it('sends what a password manager answers, with or without whose it is', async () => {
    const response = { clientDataJSON: bytes(1), authenticatorData: bytes(2), signature: bytes(3), userHandle: null as ArrayBuffer | null }
    const get = vi.fn(async () => ({ rawId: bytes(9), response }))
    vi.stubGlobal('navigator', { credentials: { get } })
    const question = { challenge: 'AQI', rpId: 'wickit.example', userVerification: 'preferred' as const, timeout: 1 }
    expect(await usePasskey(question)).toEqual({ id: 'CQ', clientData: 'AQ', data: 'Ag', signature: 'Aw' })
    response.userHandle = bytes(7)
    expect(await usePasskey(question)).toMatchObject({ user: 'Bw' })
    expect(get).toHaveBeenCalledWith({ publicKey: { ...question, challenge: Uint8Array.of(1, 2) } })
  })

  it('says in words why there is no passkey', async () => {
    const question = { challenge: 'AQI', user: { id: 'AQ', name: '', displayName: '' }, excludeCredentials: [] } as unknown as NewPasskeyQuestion
    const fails = (name: string) => {
      vi.stubGlobal('navigator', { credentials: { create: () => Promise.reject(new DOMException('', name)) } })
      return makePasskey(question)
    }
    await expect(fails('NotAllowedError')).rejects.toThrow('No passkey was made')
    await expect(fails('InvalidStateError')).rejects.toThrow('already a passkey')
  })
})
