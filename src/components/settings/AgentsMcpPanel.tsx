import { useEffect, useState } from 'react'
import { Bot, Plug, Terminal } from 'lucide-react'
import type { AcpAgentView, McpToolSpec } from '../../types/ipc'
import { listAcpAgents, listMcpTools } from '../../lib/tauri'

/**
 * What an external agent sees when it drives cogmint: the ACP agents we can
 * spawn, and the MCP tool surface we advertise (mirroring how JetBrains Air
 * publishes its agent registry and how MCP servers list their tools).
 */
export function AgentsMcpPanel() {
  const [agents, setAgents] = useState<AcpAgentView[]>([])
  const [tools, setTools] = useState<McpToolSpec[]>([])

  useEffect(() => {
    void listAcpAgents().then(setAgents).catch(() => setAgents([]))
    void listMcpTools().then(setTools).catch(() => setTools([]))
  }, [])

  return (
    <div className="space-y-4">
      <div className="space-y-2">
        <div className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Bot className="size-3.5" /> ACP agents cogmint can spawn
        </div>
        <p className="text-[10px] leading-relaxed text-fg-2">
          Agents marked <strong>native</strong> ship an Agent Client Protocol adapter; the rest are
          spawn-only (we never claim a bridge we could not verify in the shipped binary).
        </p>
        <div className="space-y-1.5">
          {agents.map((a) => (
            <div
              key={a.id}
              className="flex items-center gap-2 rounded-md border border-line bg-sunken/60 px-2.5 py-2"
            >
              <Terminal className="size-3 shrink-0 text-fg-3" />
              <span className="text-[11px] font-medium text-fg">{a.name}</span>
              <span className="font-mono text-[10px] text-fg-3">{a.command}</span>
              {a.nativeAcp && (
                <span className="rounded bg-done/15 px-1.5 py-0.5 text-[9px] text-done">native ACP</span>
              )}
              <span className={a.installed ? 'ml-auto text-[10px] text-done' : 'ml-auto text-[10px] text-fg-3'}>
                {a.installed ? 'installed' : 'not found on PATH'}
              </span>
            </div>
          ))}
        </div>
      </div>

      <div className="space-y-2">
        <div className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Plug className="size-3.5" /> MCP tools cogmint advertises
        </div>
        <p className="text-[10px] leading-relaxed text-fg-2">
          The same contract the UI uses. <strong>read</strong> tools never need consent;{' '}
          <strong>write</strong> tools are policy-gated by the approval firewall.
        </p>
        <div className="overflow-x-auto rounded-md border border-line">
          <table className="w-full text-[11px]">
            <thead>
              <tr className="border-b border-line text-left text-fg-3">
                <th className="px-2 py-1 font-medium">Tool</th>
                <th className="px-2 py-1 font-medium">Access</th>
                <th className="px-2 py-1 font-medium">What it does</th>
              </tr>
            </thead>
            <tbody>
              {tools.map((t) => (
                <tr key={t.id} className="border-b border-line/60">
                  <td className="px-2 py-1 font-mono text-fg-2">{t.id}</td>
                  <td className={t.access === 'read' ? 'px-2 py-1 text-done' : 'px-2 py-1 text-attn'}>
                    {t.access}
                  </td>
                  <td className="px-2 py-1 text-fg">{t.description}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  )
}