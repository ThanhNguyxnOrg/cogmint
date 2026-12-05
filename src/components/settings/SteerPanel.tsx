import { useCallback, useEffect, useState } from 'react'
import { Smartphone, Square } from 'lucide-react'
import {
  drainSteerAnswers,
  startSteerServer,
  steerStatus,
  stopSteerServer,
  updateSteerPanes,
} from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { writePty } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'

/**
 * LAN steering: a phone on the same network sees which agent panes need a
 * human and can answer their prompts — pairing code is the only secret, no
 * account, no relay. The phone's answers are drained here and written into
 * the panes' PTYs.
 */
export function SteerPanel() {
  const [status, setStatus] = useState<Awaited<ReturnType<typeof steerStatus>> | null>(null)
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState<string | null>(null)

  const panesById = useWorkspaceStore((s) => s.panesById)
  const workspaces = useWorkspaceStore((s) => s.workspaces)
  const queuedPrompts = useWorkspaceStore((s) => s.queuedPrompts)

  const refreshStatus = useCallback(async () => {
    try {
      setStatus(await steerStatus())
    } catch {
      setStatus(null)
    }
  }, [])

  useEffect(() => {
    void refreshStatus()
  }, [refreshStatus])

  const running = status?.running === true

  // Push the pane snapshot + drain phone answers while running.
  useEffect(() => {
    if (!running) return
    let active = true
    const tick = async () => {
      if (!active) return
      try {
        const panes = Object.values(panesById).map((p) => ({
          paneId: p.id,
          title: p.title,
          workspace: workspaces.find((w) => w.id === p.workspaceId)?.name ?? p.workspaceId,
          branch: workspaces.find((w) => w.id === p.workspaceId)?.branch ?? null,
          attention: p.attentionState,
          latestWords: p.latestWords ?? null,
          queued: queuedPrompts[p.id]?.length ?? 0,
        }))
        await updateSteerPanes(panes)
        for (const [paneId, text] of await drainSteerAnswers()) {
          await writePty(paneId, text.endsWith('\n') ? text : `${text}\n`)
        }
      } catch {
        // keep polling; the server may be restarting
      }
    }
    void tick()
    const t = window.setInterval(tick, 1000)
    return () => {
      active = false
      window.clearInterval(t)
    }
  }, [running, panesById, workspaces, queuedPrompts])

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Smartphone className="size-3.5" /> LAN steering — answer agents from your phone
        </span>
        {running ? (
          <Btn variant="ghost" onClick={async () => { await stopSteerServer(); await refreshStatus(); setNotice('Stopped.') }}>
            <Square className="size-3" /> Stop
          </Btn>
        ) : (
          <Btn
            variant="primary"
            disabled={busy}
            onClick={async () => {
              setBusy(true)
              try {
                const s = await startSteerServer()
                setStatus(s)
                setNotice(null)
              } finally {
                setBusy(false)
              }
            }}
          >
            Start
          </Btn>
        )}
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Binds to your LAN only. Open the URL on your phone, enter the pairing code once, and every
        pane that needs you can be answered from the couch. No account, no relay, no data leaves
        your network.
      </p>

      {running && (
        <div className="space-y-1.5 rounded-md border border-line bg-sunken/60 p-3">
          <div className="flex items-center justify-between text-[11px]">
            <span className="text-fg-2">URL</span>
            <span className="font-mono text-fg">{status?.lanUrl ?? '—'}</span>
          </div>
          <div className="flex items-center justify-between text-[11px]">
            <span className="text-fg-2">Pairing code</span>
            <span className="font-mono text-lg tracking-[0.3em] text-fg">{status?.code ?? '———'}</span>
          </div>
          <div className="flex items-center justify-between text-[11px]">
            <span className="text-fg-2">Phone</span>
            <span className={status?.paired ? 'text-done' : 'text-attn'}>
              {status?.paired ? 'paired' : 'waiting for code…'}
            </span>
          </div>
        </div>
      )}

      {notice && <div className="text-[11px] text-fg-2">{notice}</div>}
    </div>
  )
}
