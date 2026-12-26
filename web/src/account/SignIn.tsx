import type { ComponentChildren } from 'preact'
import { useEffect, useRef, useState } from 'preact/hooks'
import { api } from '../data/api'
import { makePasskey, noPasskeys, usePasskey } from '../data/passkey'
import { entered } from '../state/app'
import { ChangeServer } from '../ui/ChangeServer'
import { Icon, Mark } from '../ui/Icon'
import { takeCode } from './code'
import type { Stranger } from './types'

type Step =
  | { at: 'start' }
  | { at: 'code' }
  /** An invitation, for whom it was made. */
  | { at: 'name'; code: string; name: string }
  /** They are in, and have no passkey yet. */
  | { at: 'passkey' }

const said = (error: unknown): string => (error instanceof Error ? error.message : 'That did not work. Try again.')

export function SignIn({ stranger, problem: first }: { stranger: Stranger; problem: string }) {
  const [code, setCode] = useState(takeCode)
  // Without Tailscale, the first owner needs the code from the server.
  const [step, setStep] = useState<Step>({ at: code || (stranger.fresh && !stranger.vouched) ? 'code' : 'start' })
  const [name, setName] = useState('')
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState(first)
  const without = noPasskeys()

  const work = async (job: () => Promise<unknown>) => {
    if (busy) return
    setBusy(true)
    setProblem('')
    try {
      await job()
    } catch (error) {
      setProblem(said(error))
    }
    setBusy(false)
  }
  const go = (to: Step) => {
    setProblem('')
    setStep(to)
  }
  /** Someone who came with a code may have nothing for the next time. */
  const offer = async () => {
    const account = without ? null : await api.account().catch(() => null)
    if (account && account.passkeys.length === 0) go({ at: 'passkey' })
    else entered()
  }
  const enter = (typed: string, as?: string) =>
    work(async () => {
      const answer = await api.enterWithCode(typed, as)
      if ('invited' in answer) {
        setName(answer.invited)
        go({ at: 'name', code: typed, name: answer.invited })
      } else await offer()
    })
  useEffect(() => {
    // The link of an invitation or a QR code needs no more taps.
    if (code) void enter(code)
  }, [])

  const passkey = () => work(async () => {
    await api.enterWithPasskey(await usePasskey(await api.askPasskey()))
    entered()
  })
  const tailscale = () => work(async () => {
    await api.enterWithTailscale()
    entered()
  })

  if (step.at === 'passkey') {
    return (
      <Page title="Make a passkey" text="Next time you sign in with your fingerprint, your face or your password manager, such as Bitwarden." problem={problem}>
        <button
          type="button"
          class="button big"
          disabled={busy}
          onClick={() => void work(async () => {
            await api.addPasskey(await makePasskey(await api.askNewPasskey()))
            entered()
          })}
        >
          <Icon name="key" />
          Make a passkey
        </button>
        <button type="button" class="text-button" disabled={busy} onClick={entered}>
          Not now
        </button>
      </Page>
    )
  }
  if (step.at === 'name') {
    return (
      <Page title={stranger.fresh ? 'This Wickit is yours' : 'Welcome to Wickit'} text="What should Wickit call you?" problem={problem}>
        <Line
          label="Name"
          value={name}
          set={setName}
          action="Continue"
          busy={busy}
          send={() => void enter(step.code, name)}
          autocomplete="name"
        />
      </Page>
    )
  }
  if (step.at === 'code') {
    return (
      <Page
        title={stranger.fresh ? 'Set up Wickit' : 'Use a code'}
        text={
          stranger.fresh
            ? 'Type the owner code. The server writes it to its log when it starts.'
            : 'From a device that is signed in, an invitation, or your recovery code.'
        }
        problem={problem}
      >
        <Line label="Code" value={code} set={setCode} action="Continue" busy={busy} send={() => void enter(code)} code />
        <button type="button" class="text-button" disabled={busy} onClick={() => go({ at: 'start' })}>
          Other ways to sign in
        </button>
      </Page>
    )
  }
  if (stranger.fresh && stranger.vouched) {
    return (
      <Page title="Welcome to Wickit" text="You are the first one here, so this Wickit becomes yours." problem={problem}>
        <button type="button" class="button big" disabled={busy} onClick={() => void tailscale()}>
          Continue as {stranger.vouched}
        </button>
      </Page>
    )
  }
  return (
    <Page title="Sign in to Wickit" text="" problem={problem}>
      {without ? (
        <p>{without}</p>
      ) : (
        <button type="button" class="button big" disabled={busy} onClick={() => void passkey()}>
          <Icon name="key" />
          Sign in with a passkey
        </button>
      )}
      {stranger.vouched && (
        <button type="button" class="button quiet big" disabled={busy} onClick={() => void tailscale()}>
          Continue as {stranger.vouched}
        </button>
      )}
      <button type="button" class={without ? 'button big' : 'text-button'} disabled={busy} onClick={() => go({ at: 'code' })}>
        Use a code
      </button>
    </Page>
  )
}

function Page({ title, text, problem, children }: { title: string; text: string; problem: string; children: ComponentChildren }) {
  return (
    <main class="signin">
      <div>
        <Mark size={48} />
        <h1>{title}</h1>
        {text && <p>{text}</p>}
        {children}
        <p class="problem" role="alert">
          {problem}
        </p>
        <ChangeServer />
      </div>
    </main>
  )
}

function Line({
  label,
  value,
  set,
  action,
  busy,
  send,
  code,
  autocomplete = 'off',
}: {
  label: string
  value: string
  set: (text: string) => void
  action: string
  busy: boolean
  send: () => void
  code?: boolean
  autocomplete?: 'off' | 'name'
}) {
  const box = useRef<HTMLInputElement>(null)
  useEffect(() => box.current?.focus(), [])
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        if (value.trim()) send()
      }}
    >
      <input
        ref={box}
        type="text"
        aria-label={label}
        class={code ? 'big-code' : ''}
        autocomplete={autocomplete}
        autocapitalize={code ? 'characters' : 'words'}
        autocorrect="off"
        spellcheck={false}
        maxLength={60}
        value={value}
        onInput={(e) => set(e.currentTarget.value)}
      />
      <button type="submit" class="button big" disabled={busy || !value.trim()}>
        {action}
      </button>
    </form>
  )
}
