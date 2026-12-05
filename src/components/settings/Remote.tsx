import { useCallback, useEffect, useRef, useState } from 'react'
import { ChevronDown, QrCode, RefreshCw, Smartphone, Trash2 } from 'lucide-react'
import { QRCodeSVG } from 'qrcode.react'
import type { DeviceScope, DeviceView, PairingTicket, RemotePromptDraft } from '../../types/ipc'
import type { PaneRuntimeState } from '../../types/workspace'
import { classifyCompanionAddress, companionPairingUrl } from '../../lib/companionAddress'
import {
  deleteDevice,
  dismissPromptDraft,
  draftBridgeEnabled,
  listDevices,
  listPromptDrafts,
  phoneListenerUrl,
  redeemPairing,
  revokeDevice,
  sendDraftReply,
  setDraftBridgeEnabled,
  startPairing,
  startPhoneListener,
  stopPhoneListener,
} from '../../lib/tauri'
import { pasteIntoPane } from '../../lib/terminalPaste'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { Btn } from '../ui/Primitives'

function ago(ms: number | null): string {
  if (!ms) return 'never'
  const diff = Date.now() - ms
  if (diff < 0) return 'just now'
  const m = Math.floor(diff / 60_000)
  if (m < 1) return 'just now'
  if (m < 60) return `${m}m ago`
  const h = Math.floor(m / 60)
  if (h < 24) return `${h}h ago`
  return `${Math.floor(h / 24)}d ago`
}

function canSendDraft(draft: RemotePromptDraft, pane: PaneRuntimeState | undefined): boolean {
  return pane?.attentionState === 'idle' || pane?.attentionState === 'working'
    || (!!draft.replyKey && pane?.attentionState === 'needs_attention')
}

const draftDelivery = new Map<string, 'sending' | 'pasted' | 'uncertain'>()

function PhoneListener() {
  const [url, setUrl] = useState<string | null>(null)
  const [address, setAddress] = useState('127.0.0.1')
  const [port, setPort] = useState('7810')
  const [busy, setBusy] = useState(true)
  const [notice, setNotice] = useState<string | null>(null)

  useEffect(() => {
    let active = true
    void phoneListenerUrl().then((value) => {
      if (active) setUrl(value)
    }).catch(() => {
      if (active) setNotice('Could not check the phone listener.')
    }).finally(() => {
      if (active) setBusy(false)
    })
    return () => { active = false }
  }, [])

  const toggle = async () => {
    setNotice(null)
    setBusy(true)
    try {
      if (url) {
        await stopPhoneListener()
        setUrl(null)
      } else {
        setUrl(await startPhoneListener(address, Number(port)))
      }
    } catch (err) {
      setNotice(err && typeof err === 'object' && 'message' in err ? String(err.message) : String(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <section aria-label="Phone page" className="space-y-2 rounded-md border border-line p-3">
      <h3 className="text-[11px] font-semibold text-fg">Phone page</h3>
      <p className="text-[10px] leading-relaxed text-fg-2">
        Off at startup. The listener only binds to this computer’s loopback address.
        To connect a phone, use <code>tailscale serve</code> and open the resulting HTTPS URL with{' '}
        <code>/phone</code> on your tailnet. Do not use Funnel or port-forward the listener.
      </p>
      <form className="flex flex-wrap items-end gap-2" onSubmit={(e) => { e.preventDefault(); void toggle() }}>
        <label className="space-y-1 text-[10px] text-fg-2">
          <span className="block">Loopback IP address</span>
          <select value={address} disabled={busy || !!url}
            onChange={(e) => setAddress(e.target.value)}
            className="w-36 rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg">
            <option value="127.0.0.1">127.0.0.1 (IPv4)</option>
            <option value="::1">::1 (IPv6)</option>
          </select>
        </label>
        <label className="space-y-1 text-[10px] text-fg-2">
          <span className="block">Port</span>
          <input type="number" min="1" max="65535" required value={port} disabled={busy || !!url}
            onChange={(e) => setPort(e.target.value)}
            className="w-20 rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg" />
        </label>
        <Btn variant="primary" disabled={busy} type="submit">
          {url ? 'Stop phone listener' : 'Start phone listener'}
        </Btn>
      </form>
      {url && <p className="select-text break-all text-[11px] text-fg">Local only: <code>{url}</code></p>}
      {notice && <p role="alert" className="text-[10px] text-fg-2">{notice}</p>}
    </section>
  )
}

function DraftReview() {
  const [enabled, setEnabled] = useState(false)
  const [drafts, setDrafts] = useState<RemotePromptDraft[]>([])
  const [busy, setBusy] = useState(false)
  const draftRevision = useRef(0)
  const [notice, setNotice] = useState<string | null>(null)
  const panes = useWorkspaceStore((s) => s.panesById)
  const workspaces = useWorkspaceStore((s) => s.workspaces)

  useEffect(() => {
    let active = true
    let polling = false
    const refresh = async () => {
      if (polling) return
      polling = true
      const revision = draftRevision.current
      try {
        const drafts = await listPromptDrafts()
        if (active && draftRevision.current === revision) setDrafts(drafts)
      } catch {
        if (active) setNotice('Could not refresh remote drafts.')
      } finally {
        polling = false
      }
    }
    void draftBridgeEnabled().then((enabled) => {
      if (active) setEnabled(enabled)
    }).catch(() => {
      if (active) setNotice('Could not check the MCP draft bridge.')
    })
    void refresh()
    const timer = window.setInterval(() => void refresh(), 1000)
    return () => {
      active = false
      window.clearInterval(timer)
    }
  }, [])

  const run = async (action: () => Promise<void>) => {
    setBusy(true)
    setNotice(null)
    try {
      await action()
    } catch (err) {
      setNotice(err && typeof err === 'object' && 'message' in err ? String(err.message) : String(err))
    } finally {
      setBusy(false)
    }
  }

  const dismiss = async (id: string) => {
    await dismissPromptDraft(id)
    draftDelivery.delete(id)
    draftRevision.current += 1
    setDrafts((current) => current.filter((draft) => draft.id !== id))
  }

  return (
    <section aria-label="Remote draft review" className="space-y-2 rounded-md border border-line p-3">
      <div className="flex items-center justify-between gap-2">
        <h3 className="text-[11px] font-semibold text-fg">Remote draft review</h3>
        <Btn variant="ghost" disabled={busy} onClick={() => void run(async () => {
          await setDraftBridgeEnabled(!enabled)
          setEnabled(!enabled)
        })}>
          {enabled ? 'Stop MCP draft bridge' : 'Start MCP draft bridge'}
        </Btn>
      </div>
      <p className="text-[10px] leading-relaxed text-fg-2">
        Phone and MCP drafts need your confirmation here. Send pastes text without pressing Enter
        or delivers the displayed terminal key. The loopback MCP bridge is off at startup and can only propose text.
      </p>
      {notice && <p role="alert" className="text-[10px] text-fg-2">{notice}</p>}
      {drafts.length === 0 && <p className="text-[11px] text-fg-2">No drafts waiting for review.</p>}
      {drafts.map((draft) => {
        const pane = panes[draft.paneId]
        const workspace = workspaces.find((w) => w.id === pane?.workspaceId)
        const delivery = draftDelivery.get(draft.id)
        return (
          <article key={draft.id} className="space-y-2 rounded-md border border-line bg-sunken/60 p-2">
            <p className="break-all text-[10px] text-fg-2">
              From {draft.deviceLabel} · {workspace ? `${workspace.name} / ` : ''}{pane?.title ?? draft.paneId}
            </p>
            <pre className="max-h-36 overflow-auto whitespace-pre-wrap break-words text-[11px] text-fg">{draft.replyKey ? `Terminal key: ${draft.text}` : draft.text}</pre>
            {!delivery && !canSendDraft(draft, pane) && (
              <p className="text-[10px] text-fg-2">
                {draft.replyKey ? 'Waiting for a live pane.' : 'Waiting for a ready pane. Resolve any approval in the terminal first.'}
              </p>
            )}
            {delivery === 'pasted' && (
              <p className="text-[10px] text-fg-2">{draft.replyKey ? 'Already sent. Dismiss this draft to remove it.' : 'Already pasted. Dismiss this draft to remove it.'}</p>
            )}
            {delivery === 'uncertain' && (
              <p className="text-[10px] text-fg-2">Delivery is uncertain. Check the pane before dismissing this draft.</p>
            )}
            <div className="flex gap-2">
              <Btn variant="primary" disabled={busy || !!delivery || !canSendDraft(draft, pane)} onClick={() => void run(async () => {
                if (draftDelivery.has(draft.id)) return
                if (!canSendDraft(draft, useWorkspaceStore.getState().panesById[draft.paneId])) {
                  throw new Error('The pane is not ready for a local paste. The draft is still queued.')
                }
                draftDelivery.set(draft.id, 'sending')
                const pending = draft.replyKey
                  ? sendDraftReply(draft.id).then(() => true)
                  : pasteIntoPane(draft.paneId, draft.text)
                const pasted = await pending.catch(() => {
                  draftDelivery.set(draft.id, 'uncertain')
                  throw new Error('Could not confirm delivery. Check the pane for partial input before dismissing this draft.')
                })
                if (!pasted) {
                  draftDelivery.delete(draft.id)
                  throw new Error('The pane is not ready for a local paste. The draft is still queued.')
                }
                draftDelivery.set(draft.id, 'pasted')
                try {
                  await dismiss(draft.id)
                } catch {
                  throw new Error(draft.replyKey
                    ? 'The reply was sent, but could not be removed. Do not send it again.'
                    : 'The draft was pasted, but could not be removed. Do not send it again.')
                }
              })}>
                Send
              </Btn>
              <Btn variant="ghost" disabled={busy || delivery === 'sending'} onClick={() => void run(() => dismiss(draft.id))}>
                Dismiss
              </Btn>
            </div>
          </article>
        )
      })}
    </section>
  )
}

const COMPANION_ADDRESS_KEY = 'cogmint:companionAddress'

function readCompanionAddress(): string {
  try {
    return window.localStorage.getItem(COMPANION_ADDRESS_KEY) ?? ''
  } catch {
    return ''
  }
}

export function Remote() {
  const [devices, setDevices] = useState<DeviceView[]>([])
  const [ticket, setTicket] = useState<PairingTicket | null>(null)
  const [redeemed, setRedeemed] = useState<string | null>(null)
  const [scope, setScope] = useState<DeviceScope>('observer')
  const [notice, setNotice] = useState<string | null>(null)
  const [pairingBusy, setPairingBusy] = useState(false)
  const [now, setNow] = useState(Date.now)
  const [savedAddress, setSavedAddress] = useState(readCompanionAddress)
  const [addressInput, setAddressInput] = useState(savedAddress)
  const [addressError, setAddressError] = useState(false)
  const address = classifyCompanionAddress(addressInput)
  const usableAddress = address.kind === 'private' ? address.baseUrl : null
  const secondsLeft = ticket ? Math.max(0, Math.ceil((ticket.expiresAtMs - now) / 1000)) : 0
  const pairingUrl = ticket && secondsLeft > 0 && usableAddress === savedAddress
    ? companionPairingUrl(savedAddress, ticket.code)
    : null

  const refresh = useCallback(async () => {
    try {
      setDevices(await listDevices())
    } catch {
      setDevices([])
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  useEffect(() => {
    if (!ticket) return
    const timer = window.setInterval(() => {
      const time = Date.now()
      setNow(time)
      if (time >= ticket.expiresAtMs) window.clearInterval(timer)
    }, 250)
    return () => window.clearInterval(timer)
  }, [ticket])

  const saveAddress = () => {
    const value = address.kind === 'empty' ? '' : usableAddress
    if (value === null) return
    try {
      if (value) window.localStorage.setItem(COMPANION_ADDRESS_KEY, value)
      else window.localStorage.removeItem(COMPANION_ADDRESS_KEY)
      setSavedAddress(value)
      setAddressInput(value)
      setAddressError(false)
    } catch {
      setAddressError(true)
    }
  }

  const pair = async () => {
    setPairingBusy(true)
    try {
      const t = await startPairing(scope)
      setNow(Date.now())
      setTicket(t)
      setRedeemed(null)
      setNotice(null)
    } catch (e) {
      setNotice(String(e))
    } finally {
      setPairingBusy(false)
    }
  }

  const redeemLocally = async (offer: PairingTicket) => {
    const label = (document.getElementById('redeem-label') as HTMLInputElement | null)?.value || 'paired device'
    setPairingBusy(true)
    try {
      const result = await redeemPairing(offer.code, label)
      setRedeemed(result.token)
      setTicket((current) => current === offer ? null : current)
      setNotice('Copy this token now — it is shown only once.')
      await refresh()
    } catch (err) {
      setNotice(err && typeof err === 'object' && 'message' in err ? String(err.message) : String(err))
    } finally {
      setPairingBusy(false)
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Smartphone className="size-3.5" /> Local pairing
        </span>
        <Btn variant="ghost" onClick={refresh}>
          <RefreshCw className="size-3" />
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Pair devices on this machine. Observer devices can read the phone page; control devices can also
        queue text and terminal keys for local confirmation. Give control tokens only to trusted devices. The desktop stores hashes only.
      </p>

      <div className="space-y-1.5">
        <label htmlFor="companion-address" className="block text-[11px] font-semibold text-fg">
          Companion address
        </label>
        <div className="flex flex-wrap items-center gap-1.5">
          <input
            id="companion-address"
            type="url"
            value={addressInput}
            onChange={(e) => {
              setAddressInput(e.target.value)
              setAddressError(false)
            }}
            placeholder="https://host.tailnet.ts.net"
            aria-describedby="companion-address-hint"
            aria-invalid={address.kind !== 'empty' && address.kind !== 'private'}
            className="min-w-0 flex-1 rounded border border-line bg-sunken px-2 py-1.5 text-[11px] text-fg"
          />
          <Btn
            onClick={saveAddress}
            disabled={addressInput === savedAddress || (address.kind !== 'empty' && !usableAddress)}
          >
            Save address
          </Btn>
        </div>
        <p id="companion-address-hint" className="text-[10px] text-fg-2">
          Use a private LAN or Tailscale URL for the companion. Saving an address does not start a listener.
        </p>
        {address.kind === 'invalid' && (
          <p className="text-[10px] text-fg-2">Enter an HTTP or HTTPS server address or its /phone URL, without credentials, a query, or a fragment.</p>
        )}
        {address.kind === 'public' && (
          <p className="text-[10px] text-fg-2">Public addresses are not supported. Use a private LAN or Tailscale address.</p>
        )}
        {address.kind === 'unsupported-ipv6' && (
          <p className="text-[10px] text-fg-2">For IPv6, use loopback (::1) or an address in fd00::/8. The listener does not support IPv6 link-local or fc00::/8 addresses.</p>
        )}
        {address.kind === 'private' && address.warnInsecure && (
          <p role="alert" className="text-[10px] text-fg-2">
            Plain HTTP is not encrypted on this address. Pairing codes and device tokens can be read in transit.
            Use Tailscale or HTTPS instead.
          </p>
        )}
        {addressError && <p role="alert" className="text-[10px] text-fg-2">Could not save the companion address.</p>}
      </div>

      <div className="flex flex-wrap items-center gap-1.5">
        <div className="relative">
          <select
            aria-label="Pairing scope"
            value={scope}
            onChange={(e) => setScope(e.target.value as DeviceScope)}
            style={{ colorScheme: 'dark' }}
            className="appearance-none rounded border border-line bg-surface py-1.5 pl-2 pr-6 text-[11px] text-fg"
          >
            <option value="observer">observer — read only</option>
            <option value="control">control — queue drafts</option>
          </select>
          <ChevronDown aria-hidden="true" className="pointer-events-none absolute right-2 top-1/2 size-3 -translate-y-1/2 text-fg-2" />
        </div>
        <Btn variant="primary" onClick={pair} disabled={pairingBusy}>
          <QrCode className="size-3" /> {ticket ? 'Regenerate code' : 'Start pairing'}
        </Btn>
      </div>

      {ticket && (
        <div className="space-y-2 rounded-md border border-line bg-sunken/80 p-3">
          <div className="text-[10px] uppercase tracking-wide text-fg-2">
            Pairing code ({ticket.scope})
          </div>
          {secondsLeft === 0 ? (
            <p role="status" className="text-[11px] text-fg-2">Pairing code expired. Regenerate it to try again.</p>
          ) : (
            <>
              <div className="flex flex-wrap items-start gap-3">
                {pairingUrl && (
                  <QRCodeSVG
                    value={pairingUrl}
                    title="Companion pairing QR code"
                    role="img"
                    aria-label="Companion pairing QR code"
                    size={160}
                    marginSize={4}
                  />
                )}
                <div className="space-y-1">
                  <div className="font-mono text-2xl tracking-[0.3em] text-fg">{ticket.code}</div>
                  <div className="text-[10px] text-fg-2">
                    Expires in {Math.floor(secondsLeft / 60)}:{String(secondsLeft % 60).padStart(2, '0')}
                  </div>
                  {!pairingUrl && (
                    <p className="text-[10px] text-fg-2">
                      Set and save a companion address to show a QR code, or use the manual code.
                    </p>
                  )}
                </div>
              </div>
              <div className="flex items-center gap-1.5">
                <input
                  placeholder="Device label (e.g. My phone)"
                  id="redeem-label"
                  className="rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
                />
                <Btn variant="ghost" disabled={pairingBusy} onClick={() => void redeemLocally(ticket)}>
                  Redeem on this machine
                </Btn>
              </div>
            </>
          )}
        </div>
      )}
      {redeemed && (
        <div className="space-y-2 rounded-md border border-line bg-sunken/80 p-3">
          <div className="break-all font-mono text-[10px] text-fg">{redeemed}</div>
          <Btn variant="ghost" onClick={() => setRedeemed(null)}>Dismiss token</Btn>
        </div>
      )}

      {notice && <div className="text-[10px] text-fg-2">{notice}</div>}

      <PhoneListener />
      <DraftReview />

      <div className="space-y-1.5">
        {devices.map((d) => (
          <div
            key={d.id}
            className="flex items-center gap-2 rounded-md border border-line bg-sunken/60 px-2.5 py-2"
          >
            <Smartphone className="size-3 shrink-0 text-fg-3" />
            <div className="min-w-0 flex-1">
              <div className="truncate text-[11px] font-medium text-fg">
                {d.label} {d.revoked && <span className="text-fg-2">(revoked)</span>}
              </div>
              <div className="truncate text-[10px] text-fg-2">
                {d.scope} · last seen {ago(d.lastSeenAt)} · paired {ago(d.createdAt)}
              </div>
            </div>
            {!d.revoked && (
              <Btn
                variant="ghost"
                onClick={async () => {
                  await revokeDevice(d.id)
                  await refresh()
                }}
              >
                Revoke
              </Btn>
            )}
            <Btn
              variant="ghost"
              onClick={async () => {
                await deleteDevice(d.id)
                await refresh()
              }}
            >
              <Trash2 className="size-3" />
            </Btn>
          </div>
        ))}
        {devices.length === 0 && (
          <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
            No paired devices yet.
          </div>
        )}
      </div>
    </div>
  )
}