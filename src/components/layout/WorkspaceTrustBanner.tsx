import { Shield } from 'lucide-react'
import { Btn } from '../ui/Primitives'

export function WorkspaceTrustBanner({ onTrust, onManage }: { onTrust: () => void; onManage: () => void }) {
  return (
    <section aria-label="Workspace Restricted Mode" className="flex flex-wrap items-center justify-between gap-2 border-b border-cobalt/30 bg-cobalt/10 px-3 py-2 text-xs">
      <div className="flex items-center gap-2 text-fg-2">
        <Shield className="size-4 shrink-0 text-cobalt" aria-hidden="true" />
        <span><strong className="text-fg">Restricted Mode</strong> · Agents, terminals, plugins, and Git are disabled for this workspace.</span>
      </div>
      <div className="flex items-center gap-2">
        <Btn variant="ghost" onClick={onManage}>Manage Trust</Btn>
        <Btn variant="primary" onClick={onTrust}>Trust Workspace</Btn>
      </div>
    </section>
  )
}

export function RestrictedWorkspaceNotice({ children, onTrust }: { children: string; onTrust?: () => void }) {
  return (
    <div className="flex h-full min-h-0 flex-col items-center justify-center gap-2 overflow-auto p-4 text-center">
      <Shield className="size-6 shrink-0 text-cobalt" aria-hidden="true" />
      <p className="text-xs font-semibold text-fg">Restricted Mode</p>
      <p className="max-w-xs text-[11px] text-fg-2">{children}</p>
      {onTrust && <Btn variant="primary" onClick={onTrust}>Trust Workspace</Btn>}
    </div>
  )
}
