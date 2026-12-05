import { useEffect } from 'react'
import { FileCode2, RefreshCw, Terminal, Wrench } from 'lucide-react'
import type { SessionEventRecord } from '../../types/ipc'
import { useEvidenceStore } from '../../stores/useEvidenceStore'
import { Btn } from '../ui/Primitives'
import { SessionCostTable } from './SessionCostTable'
import { LooseEnds } from './LooseEnds'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'

function iconFor(kind: string) {
  if (kind === 'tool') return <Wrench className="size-3 text-cobalt" />
  if (kind === 'file') return <FileCode2 className="size-3 text-done" />
  return <Terminal className="size-3 text-fg-3" />
}

function time(ms: number): string {
  if (!ms) return '—'
  try {
    return new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
  } catch {
    return '—'
  }
}

/**
 * Session evidence: what the agents actually did, read from the same local
 * logs the cost scanner already parses. No telemetry, no mock data.
 */
export function SessionEvidence() {
  const activeWorkspace = useWorkspaceStore((s) =>
    s.activeWorkspaceId ? s.workspaces.find((w) => w.id === s.activeWorkspaceId) ?? null : null,
  )
  const panesById = useWorkspaceStore((s) => s.panesById)
  const harnesses = useWorkspaceStore((s) => s.harnesses)
  const canScan = (id: string) => id === 'claude' || id === 'codex'
  const activeHarnessId =
    Object.values(panesById).find((p) => p.workspaceId === activeWorkspace?.id && canScan(p.harnessId))?.harnessId ??
    harnesses.find((h) => h.installed && canScan(h.id))?.id ??
    null

  const { events, loading, filter, setFilter, refresh } = useEvidenceStore()

  useEffect(() => {
    void refresh()
  }, [refresh])

  return (
    <div className="space-y-2">
      <div className="flex items-center justify-between">
        <span className="text-[11px] font-semibold text-fg">
          Session evidence — what agents did (from local logs)
        </span>
        <Btn variant="ghost" onClick={() => void refresh()}>
          <RefreshCw className={`size-3 ${loading ? 'animate-spin' : ''}`} /> Refresh
        </Btn>
      </div>

      <input
        value={filter}
        onChange={(e) => setFilter(e.target.value)}
        placeholder="Filter by session id…"
        className="w-full rounded border border-line bg-surface px-2 py-1 font-mono text-[11px] text-fg"
      />

      {events.length === 0 ? (
        <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
          {loading
            ? 'Scanning local logs…'
            : 'No session events yet. Refresh after a Claude Code or Codex session uses tools.'}
        </div>
      ) : (
        <div className="max-h-72 space-y-1 overflow-y-auto rounded-md border border-line bg-sunken/40 p-1.5">
          {events.map((e: SessionEventRecord) => (
            <div
              key={`${e.harnessId}:${e.sessionId}:${e.eventKey}`}
              className="flex items-center gap-2 rounded px-1.5 py-1 hover:bg-white/[0.03]"
            >
              {iconFor(e.kind)}
              <span className="shrink-0 font-mono text-[10px] text-fg-2">{e.name}</span>
              <span className="truncate text-[11px] text-fg" title={e.detail}>
                {e.detail || '—'}
              </span>
              <span className="ml-auto shrink-0 font-mono text-[9px] text-fg-3">
                {e.sessionId.slice(0, 8)} · {time(e.timestampMs)}
              </span>
            </div>
          ))}
        </div>
      )}

      <SessionCostTable />

      <LooseEnds
        workspacePath={activeWorkspace?.path ?? null}
        harnessId={activeHarnessId}
      />
    </div>
  )
}
