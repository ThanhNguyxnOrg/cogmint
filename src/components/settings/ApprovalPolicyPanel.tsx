import { useEffect, useState } from 'react'
import { Save } from 'lucide-react'
import type { HarnessSpec } from '../../types/ipc'
import { usePolicyStore } from '../../stores/usePolicyStore'
import { Btn } from '../ui/Primitives'

interface ApprovalPolicyPanelProps {
  harnesses: HarnessSpec[]
}

const profiles: Record<string, string | undefined> = {
  claude: 'Claude Code can read the workspace README.md without asking. Other actions follow Claude Code’s regular permissions.',
  codex: 'Codex starts in its read-only sandbox and asks before actions that need approval to leave it.',
}

export function ApprovalPolicyPanel({ harnesses }: ApprovalPolicyPanelProps) {
  const { policies, saving, refresh, save } = usePolicyStore()
  const [selectedId, setSelectedId] = useState('')
  const [enabled, setEnabled] = useState(false)

  const activeId = harnesses.some((h) => h.id === selectedId) ? selectedId : harnesses[0]?.id ?? ''
  const profile = Object.hasOwn(profiles, activeId) ? profiles[activeId] : undefined
  const stored = policies[activeId]

  useEffect(() => {
    void refresh()
  }, [refresh])

  useEffect(() => {
    setEnabled(stored?.enabled ?? false)
  }, [activeId, stored])

  return (
    <div className="space-y-3">
      <label className="flex items-center gap-2 text-[11px] text-fg">
        Harness
        <select
          value={activeId}
          onChange={(e) => setSelectedId(e.target.value)}
          className="flex-1 rounded border border-line bg-surface px-2 py-1 text-[11px] text-fg"
        >
          {harnesses.map((h) => (
            <option key={h.id} value={h.id}>
              {h.name} ({h.command})
              {!h.enabled && ' — disabled'}
            </option>
          ))}
        </select>
      </label>
      <p className="text-[10px] leading-relaxed text-fg-2">
        {profile ?? 'Manual in COGMINT: no approval settings are sent to this harness.'}
      </p>
      {profile && (
        <>
          <label className="flex items-center gap-1.5 text-[11px] text-fg">
            <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
            Enable for {activeId}
          </label>
          <p className="text-[10px] leading-relaxed text-fg-2">
            Applies to the next native session, not to existing panes or WSL sessions.
            When disabled, COGMINT leaves the harness’s own configuration unchanged.
          </p>
          <Btn
            variant="primary"
            onClick={() => void save({ harnessId: activeId, enabled, updatedAt: stored?.updatedAt ?? 0 })}
            disabled={saving}
          >
            <Save size={12} /> {saving ? 'Saving…' : 'Save policy'}
          </Btn>
        </>
      )}
    </div>
  )
}