import { useCallback, useEffect, useState } from 'react'
import { AlertTriangle, Check, ScanSearch, X } from 'lucide-react'
import type { LooseEndRecord } from '../../types/ipc'
import { listLooseEnds, resolveLooseEnd, scanLooseEnds } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'

/**
 * Loose ends: what the agent itself said was left undone. Open items block
 * `git worktree remove` until acknowledged (or force-dismissed) — the
 * protocol-free safety net that also covers harnesses with no MCP support.
 */
interface LooseEndsProps {
  /** Workspace to scan (its harness + path) for a manual "scan now". */
  workspacePath?: string | null
  harnessId?: string | null
}

export function LooseEnds({ workspacePath, harnessId }: LooseEndsProps) {
  const [items, setItems] = useState<LooseEndRecord[]>([])
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState<string | null>(null)

  const refresh = useCallback(async () => {
    try {
      setItems(await listLooseEnds())
    } catch {
      setItems([])
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  const open = items.filter((i) => i.status === 'open')

  const act = async (id: number, status: string) => {
    setBusy(true)
    try {
      await resolveLooseEnd(id, status)
      await refresh()
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-2">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          {open.length > 0 && <AlertTriangle className="size-3 text-warn" />}
          Loose ends — work the agent left undone
        </span>
        <div className="flex items-center gap-1">
          {workspacePath && harnessId && (
            <Btn
              variant="ghost"
              disabled={busy}
              onClick={async () => {
                setBusy(true)
                try {
                  const res = await scanLooseEnds(harnessId, workspacePath)
                  setNotice(
                    res && res.added > 0
                      ? `Found ${res.added} loose end(s) in the latest session.`
                      : 'No loose ends declared in the latest session.',
                  )
                  await refresh()
                } finally {
                  setBusy(false)
                }
              }}
            >
              <ScanSearch className="size-3" /> Scan this workspace
            </Btn>
          )}
          <Btn variant="ghost" onClick={() => void refresh()} disabled={busy}>
            Refresh
          </Btn>
        </div>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Parsed from each agent's own final message (works for every CLI harness — no MCP
        required). While any item is <strong>open</strong>, deleting its worktree is refused.
      </p>

      {notice && <div className="text-[10px] text-fg-2">{notice}</div>}

      {open.length === 0 ? (
        <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
          No open loose ends. Worktrees can be removed freely.
        </div>
      ) : (
        <div className="space-y-1.5">
          {open.map((it) => (
            <div
              key={it.id}
              className="flex items-start gap-2 rounded-md border border-warn/40 bg-warn/[0.06] px-2.5 py-2"
            >
              <span className="mt-0.5 flex-1 text-[11px] text-fg">{it.text}</span>
              <div className="flex shrink-0 items-center gap-1">
                <Btn variant="ghost" onClick={() => act(it.id, 'acknowledged')} disabled={busy}>
                  <Check className="size-3" /> Done
                </Btn>
                <Btn
                  variant="ghost"
                  onClick={() => act(it.id, 'force_dismissed')}
                  disabled={busy}
                  title="Dismiss without doing it (recorded for the audit trail)"
                >
                  <X className="size-3" /> Dismiss
                </Btn>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}