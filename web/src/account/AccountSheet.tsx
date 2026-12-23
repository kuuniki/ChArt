import type { ComponentChildren } from 'preact'
import { useEffect, useRef, useState } from 'preact/hooks'
import { api } from '../data/api'
import { makePasskey, noPasskeys } from '../data/passkey'
import { formatWhen } from '../lib/format'
import { me, prefs, signOut } from '../state/app'
import { overlay, showToast } from '../state/ui'
import { Icon } from '../ui/Icon'
import { Modal } from '../ui/Modal'
import { CodeCard, copy } from './code'
import type { Account, OneTimeCode } from './types'

const said = (error: unknown): string => (error instanceof Error ? error.message : 'That did not work. Try again.')
const when = (t: number): string => formatWhen(t, prefs.value.zone)

type Work = (job: () => Promise<void>) => Promise<void>

export function AccountSheet({ back }: { back: boolean }) {
  const [account, setAccount] = useState<Account | null>(null)
  const [problem, setProblem] = useState('')
  const [busy, setBusy] = useState(false)
  const load = async () => {
    try {
      const now = await api.account()
      setAccount(now)
      setProblem('')
      if (me.peek() && me.peek()!.name !== now.name) me.value = { ...me.peek()!, name: now.name }
    } catch (error) {
      setProblem(said(error))
    }
  }
  useEffect(() => void load(), [])
  /** One thing at a time, then everything is read again. */
  const work: Work = async (job) => {
    if (busy) return
    setBusy(true)
    try {
      await job()
      await load()
    } catch (error) {
      showToast(said(error))
    }
    setBusy(false)
  }
  const close = () => {
    overlay.value = back ? { kind: 'settings' } : null
  }
  return (
    <Modal class="sheet settings-sheet" label="Account" close={close}>
      <header class="sheet-head">
        <h2>Account</h2>
        <button type="button" class="square" aria-label="Close" title="Close" onClick={close}>
          <Icon name="multiply" />
        </button>
      </header>
      <div class="settings account" aria-busy={busy}>
        {problem && (
          <p class="alert" role="alert">
            {problem}{' '}
            <button type="button" class="text-button" onClick={() => void load()}>
              Try again
            </button>
          </p>
        )}
        {account && (
          <>
            <section class="group">
              <Named
                name={account.name}
                note={account.owner ? 'Owner of this Wickit' : 'Invited by the owner'}
                rename={(name) => work(() => api.changeAccount({ name }))}
              />
            </section>
            <Passkeys account={account} work={work} busy={busy} />
            {me.value?.session && <Devices account={account} work={work} busy={busy} reload={load} />}
            <Recovery account={account} work={work} busy={busy} />
            {account.owner && <People account={account} work={work} busy={busy} />}
            {me.value?.session && <Leave account={account} work={work} busy={busy} />}
          </>
        )}
      </div>
    </Modal>
  )
}

interface Part {
  account: Account
  work: Work
  busy: boolean
}

/** A row with a name that can be changed in place. */
function Named({ name, note, rename, children }: { name: string; note: string; rename: (name: string) => Promise<void>; children?: ComponentChildren }) {
  const [text, setText] = useState<string | null>(null)
  if (text !== null) {
    return (
      <NameForm
        label="Name"
        value={text}
        action="Save"
        cancel={() => setText(null)}
        send={(given) => {
          setText(null)
          if (given !== name) void rename(given)
        }}
      />
    )
  }
  return (
    <div class="entry">
      <span>
        <b>{name}</b>
        <small>{note}</small>
      </span>
      <button type="button" class="text-button" aria-label={`Rename ${name}`} onClick={() => setText(name)}>
        Rename
      </button>
      {children}
    </div>
  )
}

function NameForm({ label, value, action, send, cancel }: { label: string; value: string; action: string; send: (name: string) => void; cancel: () => void }) {
  const [text, setText] = useState(value)
  const box = useRef<HTMLInputElement>(null)
  useEffect(() => box.current?.select(), [])
  return (
    <form
      class="entry-form"
      onSubmit={(e) => {
        e.preventDefault()
        if (text.trim()) send(text.trim())
      }}
      onKeyDown={(e) => {
        if (e.key !== 'Escape') return
        // Only this form, not the whole sheet.
        e.preventDefault()
        e.stopPropagation()
        cancel()
      }}
    >
      <input ref={box} type="text" aria-label={label} placeholder={label} maxLength={40} autocomplete="off" value={text} onInput={(e) => setText(e.currentTarget.value)} />
      <button type="submit" class="button" disabled={!text.trim()}>
        {action}
      </button>
      <button type="button" class="button quiet" onClick={cancel}>
        Cancel
      </button>
    </form>
  )
}

/** Asks once more, in place. */
function Sure({ text, action, yes, no, busy }: { text: string; action: string; yes: () => void; no: () => void; busy: boolean }) {
  return (
    <div class="keys-ask" role="group">
      <p>{text}</p>
      <div class="keys-actions">
        <button type="button" class="button quiet" onClick={no}>
          Cancel
        </button>
        <button type="button" class="button danger" disabled={busy} onClick={yes}>
          {action}
        </button>
      </div>
    </div>
  )
}

function Passkeys({ account, work, busy }: Part) {
  const [removing, setRemoving] = useState<string | null>(null)
  const { passkeys, tailscale } = account
  const without = noPasskeys()
  const add = () =>
    work(async () => {
      const made = await api.addPasskey(await makePasskey(await api.askNewPasskey()))
      showToast(`Passkey saved in ${made.name}`)
    })
  return (
    <section class="group">
      <h2>Passkeys</h2>
      {passkeys.length === 0 && <p class="lead">Sign in with your fingerprint, your face or a password manager such as Bitwarden. No password to remember.</p>}
      <ul>
        {passkeys.map((p) => (
          <li key={p.id}>
            {removing === p.id ? (
              <Sure
                text={`Remove “${p.name}”? You cannot sign in with it any more. Delete it in your password manager too.`}
                action="Remove passkey"
                busy={busy}
                no={() => setRemoving(null)}
                yes={() => {
                  setRemoving(null)
                  void work(() => api.removePasskey(p.id))
                }}
              />
            ) : (
              <Named
                name={p.name}
                note={`${p.host === location.hostname ? '' : `For ${p.host}. `}${p.used ? `Last used ${when(p.used)}` : `Made ${when(p.made)}`}`}
                rename={(name) => work(() => api.renamePasskey(p.id, name))}
              >
                <button type="button" class="text-button danger" aria-label={`Remove ${p.name}`} onClick={() => setRemoving(p.id)}>
                  Remove
                </button>
              </Named>
            )}
          </li>
        ))}
      </ul>
      {without ? (
        <p class="fine">{without}</p>
      ) : (
        <button type="button" class={passkeys.length === 0 ? 'button' : 'button quiet'} disabled={busy} onClick={() => void add()}>
          Add a passkey
        </button>
      )}
      {tailscale && passkeys.length > 0 && (
        <button
          type="button"
          class="switch-row"
          role="switch"
          aria-checked={!tailscale.direct}
          disabled={busy}
          onClick={() =>
            void work(async () => {
              await api.changeAccount({ direct: !tailscale.direct })
              if (tailscale.direct && !account.recovery) showToast('Make a recovery code too, in case you lose your passkeys.')
            })
          }
        >
          <span>
            Always ask for a passkey
            <small>
              {tailscale.direct
                ? `Off: devices that Tailscale knows as ${tailscale.login} get in without one.`
                : 'On: Tailscale alone lets nobody in.'}
            </small>
          </span>
          <i class="switch" />
        </button>
      )}
    </section>
  )
}

const WAYS: Record<string, string> = {
  passkey: 'Signed in with a passkey',
  tailscale: 'Signed in through Tailscale',
  device: 'Signed in with a code from another device',
  recovery: 'Signed in with the recovery code',
  invitation: 'Signed in with an invitation',
}

function Devices({ account, work, busy, reload }: Part & { reload: () => Promise<void> }) {
  const [made, setMade] = useState<OneTimeCode | null>(null)
  const before = useRef<Set<string>>(new Set())
  const { sessions } = account
  useEffect(() => {
    if (!made) return
    // Looks whether the other device is in.
    const timer = setInterval(() => void reload(), 3000)
    return () => clearInterval(timer)
  }, [made])
  const fresh = made && sessions.find((s) => !before.current.has(s.id))
  useEffect(() => {
    if (!fresh) return
    setMade(null)
    showToast(`${fresh.name} is signed in`)
  }, [fresh?.id])
  return (
    <section class="group">
      <h2>Signed-in devices</h2>
      <ul>
        {sessions.map((s) => (
          <li key={s.id} class="entry" title={`${WAYS[s.way] ?? 'Signed in'}, ${when(s.made)}`}>
            <span>
              <b>{s.name}</b>
              <small>{s.here ? 'This device' : `Last used ${when(s.seen)}`}</small>
            </span>
            {!s.here && (
              <button type="button" class="text-button danger" aria-label={`Sign out ${s.name}`} disabled={busy} onClick={() => void work(() => api.endSession(s.id))}>
                Sign out
              </button>
            )}
          </li>
        ))}
      </ul>
      {made ? (
        <CodeCard made={made} qr>
          Point the camera of the other device at this. In the Wickit app on a Home Screen, tap Use a code and type it.
        </CodeCard>
      ) : (
        <div class="keys-actions">
          <button
            type="button"
            class="button quiet"
            disabled={busy}
            onClick={() =>
              void work(async () => {
                const code = await api.deviceCode()
                before.current = new Set((await api.account()).sessions.map((s) => s.id))
                setMade(code)
              })
            }
          >
            Sign in another device
          </button>
          {sessions.length > 1 && (
            <button type="button" class="button quiet danger" disabled={busy} onClick={() => void work(() => api.endOtherSessions())}>
              Sign out all others
            </button>
          )}
        </div>
      )}
    </section>
  )
}

function Recovery({ account, work, busy }: Part) {
  const [made, setMade] = useState<OneTimeCode | null>(null)
  return (
    <section class="group">
      <h2>Recovery code</h2>
      {made ? (
        <div class="code-card">
          <div>
            <p>Save this in your password manager now. Wickit does not show it again.</p>
            <output class="big-code">{made.code}</output>
            <div class="keys-actions">
              <button type="button" class="button quiet" onClick={() => void copy(made.code, 'Recovery code')}>
                Copy code
              </button>
              <button type="button" class="button quiet" onClick={() => setMade(null)}>
                I saved it
              </button>
            </div>
          </div>
        </div>
      ) : (
        <>
          <p class="lead">
            {account.recovery
              ? `Made ${when(account.recovery)}. It lets you in once if you lose your passkeys. A new one replaces it.`
              : 'Lets you in once if you lose your passkeys. You have none yet.'}
          </p>
          <button type="button" class="button quiet" disabled={busy} onClick={() => void work(async () => setMade(await api.recoveryCode()))}>
            {account.recovery ? 'Make a new one' : 'Make a recovery code'}
          </button>
        </>
      )}
    </section>
  )
}

function People({ account, work, busy }: Part) {
  const [inviting, setInviting] = useState(false)
  const [invited, setInvited] = useState<{ name: string; made: OneTimeCode } | null>(null)
  const [removing, setRemoving] = useState<number | null>(null)
  const [helped, setHelped] = useState<{ id: number; made: OneTimeCode } | null>(null)
  const people = account.people ?? []
  const invites = account.invites ?? []
  return (
    <section class="group">
      <h2>People</h2>
      <p class="lead">
        {'Everyone has their own layouts, drawings, alerts and indicators. They see crypto only: Alpaca and OANDA give their free data to you alone.'}
      </p>
      <ul>
        {people.map((p) => (
          <li key={p.id}>
            {removing === p.id ? (
              <Sure
                text={`Remove ${p.name} with all their layouts, drawings, alerts and indicators? This cannot be undone.`}
                action={`Remove ${p.name}`}
                busy={busy}
                no={() => setRemoving(null)}
                yes={() => {
                  setRemoving(null)
                  void work(() => api.removePerson(p.id))
                }}
              />
            ) : (
              <div class="entry">
                <span>
                  <b>{p.name}</b>
                  <small>{p.seen ? `Last here ${when(p.seen)}` : 'Not signed in anywhere'}</small>
                </span>
                <button
                  type="button"
                  class="text-button"
                  aria-label={`New code for ${p.name}`}
                  disabled={busy}
                  onClick={() => void work(async () => setHelped({ id: p.id, made: await api.codeFor(p.id) }))}
                >
                  New code
                </button>
                <button type="button" class="text-button danger" aria-label={`Remove ${p.name}`} onClick={() => setRemoving(p.id)}>
                  Remove
                </button>
              </div>
            )}
            {helped?.id === p.id && <CodeCard made={helped.made}>{`Send this to ${p.name} to sign in again.`}</CodeCard>}
          </li>
        ))}
        {invites.map((i) => (
          <li key={i.id}>
            <div class="entry">
              <span>
                <b>{i.name || 'Someone'}</b>
                <small>Invited, until {when(i.ends)}</small>
              </span>
              <button
                type="button"
                class="text-button danger"
                aria-label={`Take back the invitation for ${i.name || 'someone'}`}
                disabled={busy}
                onClick={() => void work(() => api.takeBack(i.id))}
              >
                Take back
              </button>
            </div>
            {invited?.made.ends === i.ends && invited.name === i.name && (
              <CodeCard made={invited.made}>{`Send this to ${i.name}. Their device has to reach this address, so share the server with them in Tailscale first.`}</CodeCard>
            )}
          </li>
        ))}
      </ul>
      {inviting ? (
        <NameForm
          label="Their name"
          value=""
          action="Invite"
          cancel={() => setInviting(false)}
          send={(name) => {
            setInviting(false)
            void work(async () => setInvited({ name, made: await api.invite(name) }))
          }}
        />
      ) : (
        <button type="button" class="button quiet" disabled={busy} onClick={() => setInviting(true)}>
          Invite someone
        </button>
      )}
    </section>
  )
}

function Leave({ account, work, busy }: Part) {
  const [asking, setAsking] = useState(false)
  if (asking) {
    return (
      <section class="group">
        <Sure
          text="Delete your account with all your layouts, drawings, alerts and indicators? This cannot be undone."
          action="Delete my account"
          busy={busy}
          no={() => setAsking(false)}
          yes={() => void work(() => signOut(api.deleteAccount))}
        />
      </section>
    )
  }
  return (
    <section class="group">
      <div class="keys-actions">
        <button type="button" class="button quiet" disabled={busy} onClick={() => void work(() => signOut())}>
          Sign out
        </button>
        {!account.owner && (
          <button type="button" class="button quiet danger" onClick={() => setAsking(true)}>
            Delete my account
          </button>
        )}
      </div>
    </section>
  )
}
