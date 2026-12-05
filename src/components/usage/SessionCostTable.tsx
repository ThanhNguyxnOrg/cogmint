import { useCallback, useEffect, useState } from 'react'
import { listSessionAttribution } from '../../lib/tauri'
import type { SessionAttribution } from '../../types/ipc'

function money(n: number): string {
  return n >= 0.01 ? `$${n.toFixed(2)}` : `$${n.toFixed(4)}`
}

/**
 * Real cost per session with the tools it used — the local counterpart of
 * Air's per-session credits and Langfuse's cost-per-trace. Derived from the
 * same local logs the cost scanner already reads (zero telemetry).
 */
export function SessionCostTable() {
  const [rows, setRows] = useState<SessionAttribution[]>([])

  const refresh = useCallback(async () => {
    try {
      setRows(await listSessionAttribution(30))
    } catch {
      setRows([])
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  return (
    <div className="space-y-2">
      <div className="flex items-center justify-between">
        <span className="text-[11px] font-semibold text-fg">Cost by session (last 30 days)</span>
        <button
          type="button"
          onClick={() => void refresh()}
          className="rounded px-1.5 py-0.5 text-[10px] text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
        >
          Refresh
        </button>
      </div>

      {rows.length === 0 ? (
        <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
          No sessions yet. Each Claude Code / Codex session appears here with its real cost and the
          tools it used.
        </div>
      ) : (
        <div className="overflow-x-auto rounded-md border border-line">
          <table className="w-full text-[11px]">
            <thead>
              <tr className="border-b border-line text-left text-fg-3">
                <th className="px-2 py-1 font-medium">Harness</th>
                <th className="px-2 py-1 font-medium">Session</th>
                <th className="px-2 py-1 text-right font-medium">Cost</th>
                <th className="px-2 py-1 text-right font-medium">Msgs</th>
                <th className="px-2 py-1 font-medium">Tools used</th>
              </tr>
            </thead>
            <tbody>
              {rows.slice(0, 25).map((r) => (
                <tr key={`${r.harnessId}:${r.sessionId}`} className="border-b border-line/60">
                  <td className="px-2 py-1 font-mono text-fg-2">{r.harnessId}</td>
                  <td className="px-2 py-1 font-mono text-fg-2" title={r.sessionId}>
                    {r.sessionId.length > 12 ? `${r.sessionId.slice(0, 12)}…` : r.sessionId}
                  </td>
                  <td className="px-2 py-1 text-right font-mono tabular-nums text-fg">
                    {money(r.costUsd)}
                  </td>
                  <td className="px-2 py-1 text-right font-mono tabular-nums text-fg-2">
                    {r.messageCount}
                  </td>
                  <td className="px-2 py-1">
                    <span className="line-clamp-1 text-fg-2" title={r.tools.join(', ')}>
                      {r.tools.length > 0 ? r.tools.join(', ') : '—'}
                    </span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  )
}