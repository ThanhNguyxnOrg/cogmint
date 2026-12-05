import { useCallback, useEffect, useState } from 'react'
import { QrCode, RefreshCw, Smartphone, Trash2 } from 'lucide-react'
import type { DeviceScope, DeviceView, PairingTicket } from '../../types/ipc'
import {
  deleteDevice,
  listDevices,
  redeemPairing,
  revokeDevice,
  startPairing,
} from '../../lib/tauri'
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

export function Remote() {
  const [devices, setDevices] = useState<DeviceView[]>([])
  const [ticket, setTicket] = useState<PairingTicket | null>(null)
  const [redeemed, setRedeemed] = useState<string | null>(null)
  const [scope, setScope] = useState<DeviceScope>('observer')
  const [notice, setNotice] = useState<string | null>(null)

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

  const pair = async () => {
    try {
      const t = await startPairing(scope)
      setTicket(t)
      setRedeemed(null)
      setNotice('This code can be redeemed locally for 2 minutes.')
    } catch (e) {
      setNotice(String(e))
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Smartphone className="size-3.5" /> Remote pairing preview
        </span>
        <Btn variant="ghost" onClick={refresh}>
          <RefreshCw className="size-3" />
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Test pairing on this machine. No remote listener or terminal control is enabled.
        The observer and control scopes are reserved for future use, and neither can answer
        approval prompts. Tokens are stored only as hashes.
      </p>

      <div className="flex items-center gap-1.5">
        <select
          value={scope}
          onChange={(e) => setScope(e.target.value as DeviceScope)}
          className="rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
        >
          <option value="observer">observer — read only</option>
          <option value="control">control — also send prompts</option>
        </select>
        <Btn variant="primary" onClick={pair}>
          <QrCode className="size-3" /> Start pairing
        </Btn>
      </div>

      {ticket && (
        <div className="space-y-2 rounded-md border border-line bg-sunken/80 p-3">
          <div className="text-[10px] uppercase tracking-wide text-fg-2">
            Pairing code ({ticket.scope})
          </div>
          <div className="font-mono text-2xl tracking-[0.3em] text-fg">{ticket.code}</div>
          <div className="text-[10px] text-fg-2">
            Expires {new Date(ticket.expiresAtMs).toLocaleTimeString()}
          </div>
          <div className="flex items-center gap-1.5">
            <input
              placeholder="Device label (e.g. My phone)"
              id="redeem-label"
              className="rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
            />
            <Btn
              variant="ghost"
              onClick={async () => {
                const label =
                  (document.getElementById('redeem-label') as HTMLInputElement | null)?.value ||
                  'paired device'
                try {
                  const result = await redeemPairing(ticket.code, label)
                  setRedeemed(result.token)
                  setTicket((current) => current === ticket ? null : current)
                  setNotice('Copy this token now — it is shown only once.')
                  await refresh()
                } catch (err) {
                  setNotice(err && typeof err === 'object' && 'message' in err ? String(err.message) : String(err))
                }
              }}
            >
              Redeem on this machine (test)
            </Btn>
          </div>
        </div>
      )}
      {redeemed && (
        <div className="space-y-2 rounded-md border border-line bg-sunken/80 p-3">
          <div className="break-all font-mono text-[10px] text-fg">{redeemed}</div>
          <Btn variant="ghost" onClick={() => setRedeemed(null)}>Dismiss token</Btn>
        </div>
      )}

      {notice && <div className="text-[10px] text-fg-2">{notice}</div>}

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