import { useEffect, useState } from 'react'
import { Plus, RotateCcw, Save, Trash2 } from 'lucide-react'
import type { ApprovalPolicyView, HarnessSpec } from '../../types/ipc'
import { usePolicyStore } from '../../stores/usePolicyStore'
import { Btn } from '../ui/Primitives'

interface ApprovalPolicyPanelProps {
  harnesses: HarnessSpec[]
}

/**
 * Firewall UI: per-harness rules that decide which approval prompts COGMINT
 * may answer automatically and which always reach you. First matching rule wins.
 */
export function ApprovalPolicyPanel({ harnesses }: ApprovalPolicyPanelProps) {
  const { policies, saving, refresh, save } = usePolicyStore()
  const [selectedId, setSelectedId] = useState('')
  const [draft, setDraft] = useState<ApprovalPolicyView | null>(null)

  const activeId = harnesses.some((h) => h.id === selectedId) ? selectedId : harnesses[0]?.id ?? ''
  const stored = policies[activeId] ?? null

  useEffect(() => {
    void refresh()
  }, [refresh])

  useEffect(() => {
    setDraft(
      stored ?? {
        harnessId: activeId,
        enabled: false,
        rules: [],
        updatedAt: 0,
      },
    )
  }, [activeId, stored])

  if (!draft) return null

  const update = (next: Partial<ApprovalPolicyView>) =>
    setDraft({ ...draft, ...next })

  const onSave = async () => {
    await save({ ...draft, harnessId: activeId })
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="text-[11px] font-semibold text-fg">
          Approval firewall — who answers the prompts
        </span>
        <label className="flex items-center gap-1.5 text-[11px] text-fg">
          <input
            type="checkbox"
            checked={draft.enabled}
            onChange={(e) => update({ enabled: e.target.checked })}
          />
          Enable for {activeId || 'harness'}
        </label>
      </div>

      <div className="flex items-center gap-2">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">Harness</span>
        <select
          aria-label="Harness"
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
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        First matching rule wins; no match always asks you. Rules match against the
        pane's prompt text. By default, no rule allows automatic approval.
      </p>

      <div className="max-h-64 space-y-1.5 overflow-y-auto rounded-md border border-line bg-sunken/60 p-2">
        {draft.rules.map((rule, i) => (
          <div key={i} className="flex items-center gap-1.5">
            <input
              aria-label={`Rule ${i + 1} pattern`}
              value={rule.pattern}
              onChange={(e) => {
                const rules = [...draft.rules]
                rules[i] = { ...rules[i], pattern: e.target.value }
                update({ rules })
              }}
              className="flex-1 rounded border border-line bg-surface px-2 py-1 font-mono text-[11px] text-fg"
            />
            <select
              value={rule.action}
              onChange={(e) => {
                const rules = [...draft.rules]
                rules[i] = { ...rules[i], action: e.target.value }
                update({ rules })
              }}
              className="rounded border border-line bg-surface px-1.5 py-1 text-[10px] text-fg"
            >
              <option value="auto_approve">auto-approve</option>
              <option value="ask">always ask</option>
              <option value="ignore">ignore</option>
            </select>
            <button
              type="button"
              onClick={() => update({ rules: draft.rules.filter((_, j) => j !== i) })}
              className="rounded p-1 text-fg-3 hover:text-fail cursor-pointer"
              title="Remove rule"
            >
              <Trash2 className="size-3" />
            </button>
          </div>
        ))}
      </div>

      <div className="flex flex-wrap items-center gap-1.5">
        <Btn
          variant="ghost"
          onClick={() => update({ rules: [...draft.rules, { pattern: '', action: 'ask' }] })}
        >
          <Plus size={12} /> Rule
        </Btn>
        <Btn variant="ghost" onClick={() => update({ rules: [] })}>
          <RotateCcw size={12} /> Restore defaults
        </Btn>
        <Btn variant="primary" onClick={onSave} disabled={saving}>
          <Save size={12} /> {saving ? 'Saving…' : 'Save policy'}
        </Btn>
      </div>
    </div>
  )
}