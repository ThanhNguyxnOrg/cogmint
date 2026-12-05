import { useEffect, useState } from 'react'
import { Save } from 'lucide-react'
import type { HarnessSpec, NativeApprovalPolicy } from '../../types/ipc'
import { usePolicyStore } from '../../stores/usePolicyStore'
import { Btn } from '../ui/Primitives'

interface ApprovalPolicyPanelProps {
  harnesses: HarnessSpec[]
}

const controlClass = 'rounded border border-line bg-surface px-2 py-1 text-[11px] text-fg'

type CodexPolicy = Extract<NativeApprovalPolicy, { kind: 'codex' }>
const defaultCodex: CodexPolicy = {
  kind: 'codex',
  enabled: false,
  approval: 'on-request',
  sandbox: 'read-only',
}

export function ApprovalPolicyPanel({ harnesses }: ApprovalPolicyPanelProps) {
  const { policies, refresh } = usePolicyStore()
  const [selectedId, setSelectedId] = useState('')

  const activeId = harnesses.some((h) => h.id === selectedId) ? selectedId : harnesses[0]?.id ?? ''
  const supported = activeId === 'claude' || activeId === 'codex'

  useEffect(() => {
    void refresh()
  }, [refresh])

  return (
    <div className="space-y-3">
      <label className="flex items-center gap-2 text-[11px] text-fg">
        Harness
        <select
          value={activeId}
          onChange={(e) => setSelectedId(e.target.value)}
          className={`flex-1 ${controlClass}`}
        >
          {harnesses.map((h) => (
            <option key={h.id} value={h.id}>
              {h.name} ({h.command})
              {!h.enabled && ' — disabled'}
            </option>
          ))}
        </select>
      </label>
      {supported ? (
        <PolicyEditor key={activeId} kind={activeId} stored={policies[activeId]?.policy} />
      ) : (
        <p className="text-[10px] leading-relaxed text-fg-2">
          Manual in COGMINT: no approval settings are sent to this harness.
        </p>
      )}
    </div>
  )
}

function PolicyEditor({ kind, stored }: { kind: NativeApprovalPolicy['kind']; stored?: NativeApprovalPolicy }) {
  const { saving, save } = usePolicyStore()
  const [allow, setAllow] = useState('')
  const [deny, setDeny] = useState('')
  const [codex, setCodex] = useState(defaultCodex)
  const [error, setError] = useState('')

  useEffect(() => {
    setAllow(stored?.kind === 'claude' ? stored.allow.join('\n') : '')
    setDeny(stored?.kind === 'claude' ? stored.deny.join('\n') : '')
    setCodex(stored?.kind === 'codex' ? stored : defaultCodex)
  }, [stored])

  async function saveDraft() {
    setError('')
    const lines = (text: string) => text.split(/\r?\n/).map((line) => line.trim()).filter(Boolean)
    try {
      await save(kind === 'claude' ? { kind, allow: lines(allow), deny: lines(deny) } : codex)
    } catch (e) {
      setError(e && typeof e === 'object' && 'message' in e ? String(e.message) : String(e))
    }
  }

  return (
    <>
      {kind === 'claude' ? (
        <>
          <p className="text-[10px] leading-relaxed text-fg-2">
            Enter one Claude Code permission rule per line. Deny rules take precedence. Empty lists send no flags.
          </p>
          <label className="flex flex-col gap-1 text-[11px] text-fg">
            Allow rules
            <textarea className={controlClass} rows={3} value={allow} onChange={(e) => setAllow(e.target.value)} placeholder="Bash(npm run test:*)" />
          </label>
          <label className="flex flex-col gap-1 text-[11px] text-fg">
            Deny rules
            <textarea className={controlClass} rows={3} value={deny} onChange={(e) => setDeny(e.target.value)} placeholder="Read(./src/**)" />
          </label>
          <p className="text-[10px] leading-relaxed text-fg-2">On Windows, rules require the native Claude executable, not a command shim.</p>
        </>
      ) : (
        <>
          <label className="flex items-center gap-1.5 text-[11px] text-fg">
            <input type="checkbox" checked={codex.enabled} onChange={(e) => setCodex({ ...codex, enabled: e.target.checked })} />
            Enable for codex
          </label>
          <label className="flex items-center gap-2 text-[11px] text-fg">
            Approval policy
            <select className={controlClass} value={codex.approval} onChange={(e) => setCodex({ ...codex, approval: e.target.value as CodexPolicy['approval'] })}>
              <option value="on-request">on-request</option>
              <option value="never">never</option>
              <option value="untrusted" disabled>untrusted (retired by Codex)</option>
            </select>
          </label>
          <label className="flex items-center gap-2 text-[11px] text-fg">
            Sandbox
            <select className={controlClass} value={codex.sandbox} onChange={(e) => setCodex({ ...codex, sandbox: e.target.value as CodexPolicy['sandbox'] })}>
              <option value="read-only">read-only</option>
              <option value="workspace-write">workspace-write</option>
            </select>
          </label>
          <p className="text-[10px] leading-relaxed text-fg-2">
            When disabled, no flags are sent and Codex uses its own configuration.
          </p>
          {(codex.approval === 'never' || codex.sandbox === 'workspace-write') && (
            <p role="status" className="text-[11px] text-fg">
              Warning: {codex.approval === 'never' && 'Codex will not ask for approval to leave the sandbox. '}
              {codex.sandbox === 'workspace-write' && 'Codex can modify workspace files without asking.'}
            </p>
          )}
        </>
      )}
      <p className="text-[10px] leading-relaxed text-fg-2">
        Applies to the next native session, not to existing panes or WSL sessions.
      </p>
      {error && <p role="alert" className="text-[11px] text-fg">{error}</p>}
      <Btn variant="primary" onClick={() => void saveDraft()} disabled={saving}>
        <Save size={12} /> {saving ? 'Saving…' : 'Save policy'}
      </Btn>
    </>
  )
}