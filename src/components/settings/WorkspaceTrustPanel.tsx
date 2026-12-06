import { useEffect, useState } from 'react'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { Btn } from '../ui/Primitives'

export function WorkspaceTrustPanel() {
  const workspace = useWorkspaceStore((s) => s.workspaces.find((w) => w.id === s.activeWorkspaceId))
  const trustedPaths = useWorkspaceStore((s) => s.trustedWorkspaces)
  const loadTrustedPaths = useWorkspaceStore((s) => s.loadTrustedWorkspaces)
  const trust = useWorkspaceStore((s) => s.trustWorkspace)
  const revoke = useWorkspaceStore((s) => s.revokeWorkspaceTrust)
  const revokePath = useWorkspaceStore((s) => s.revokeTrustedPath)
  const [pending, setPending] = useState(false)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let active = true
    void loadTrustedPaths().catch(() => {
      if (active) setError('Could not load trusted workspace paths.')
    }).finally(() => { if (active) setLoading(false) })
    return () => { active = false }
  }, [loadTrustedPaths])

  const changeTrust = async (action: () => Promise<void>) => {
    setPending(true)
    setError(null)
    try {
      await action()
    } catch (cause) {
      const message = (cause as { message?: string } | null)?.message
      setError(message || 'Could not update workspace trust. Try again.')
    } finally {
      setPending(false)
    }
  }

  return (
    <div className="space-y-5 text-xs text-fg-2">
      <section aria-label="Active workspace trust" className="rounded-lg border border-line bg-raised p-3">
        {workspace ? (
          <>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p><strong className="text-fg">{workspace.name}</strong> · {workspace.trusted ? 'Trusted' : 'Restricted Mode'}</p>
              <Btn
                variant={workspace.trusted ? 'ghost' : 'primary'}
                disabled={pending || loading || (!workspace.trusted && workspace.unavailable)}
                onClick={() => void changeTrust(() => workspace.trusted ? revoke(workspace.id) : trust(workspace.id))}
              >
                {workspace.trusted ? 'Revoke Workspace Trust' : 'Trust Workspace'}
              </Btn>
            </div>
            <p className="mt-1 break-all font-mono text-[11px] text-fg-3">{workspace.path}</p>
          </>
        ) : <p>No active workspace.</p>}
        <p className="mt-2 leading-5">Trust enables agents, terminals, plugins, and Git. Revoking trust stops running terminals and preserves saved layouts.</p>
      </section>
      <section aria-label="Trusted workspace paths">
        <h3 className="mb-2 text-xs font-semibold text-fg">Trusted workspace paths</h3>
        {loading ? <p>Loading trusted workspace paths…</p> : trustedPaths.length === 0 ? <p>No trusted workspace paths.</p> : (
          <ul className="divide-y divide-line rounded-lg border border-line">
            {trustedPaths.map((path) => (
              <li key={path.canonicalPath} className="flex items-center justify-between gap-2 p-2">
                <span className="min-w-0 break-all font-mono text-[11px]" title={path.canonicalPath}>{path.displayPath}</span>
                <Btn variant="ghost" aria-label={`Revoke trust for ${path.displayPath}`} disabled={pending} onClick={() => void changeTrust(() => revokePath(path.canonicalPath))}>
                  Revoke
                </Btn>
              </li>
            ))}
          </ul>
        )}
      </section>
      {error && <p role="alert" className="text-fail">{error}</p>}
    </div>
  )
}
