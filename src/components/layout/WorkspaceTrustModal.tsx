import { useEffect, useId, useRef, useState } from 'react'
import { ShieldAlert } from 'lucide-react'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import type { WorkspaceRecord } from '../../types/workspace'
import { Btn } from '../ui/Primitives'

export function WorkspaceTrustModal({ workspace, onDismiss, onTrusted }: {
  workspace: WorkspaceRecord
  onDismiss: () => void
  onTrusted: () => void
}) {
  const titleId = useId()
  const stayButton = useRef<HTMLButtonElement>(null)
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const trust = useWorkspaceStore((s) => s.trustWorkspace)

  useEffect(() => {
    const previous = document.activeElement
    stayButton.current?.focus()
    return () => { if (previous instanceof HTMLElement) previous.focus() }
  }, [])

  const grantTrust = async () => {
    setPending(true)
    setError(null)
    try {
      await trust(workspace.id)
      onTrusted()
    } catch (cause) {
      const message = (cause as { message?: string } | null)?.message
      setError(message || 'Could not trust this workspace. Try again.')
    } finally {
      setPending(false)
    }
  }

  return (
    <div className="fixed inset-0 z-[60] flex items-center justify-center bg-black/60 p-4 backdrop-blur-[2px]">
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="w-full max-w-lg animate-modal-in rounded-xl border border-line-strong bg-raised p-5 shadow-2xl"
        onKeyDown={(event) => {
          if (event.key === 'Escape' && !pending) onDismiss()
          if (event.key === 'Tab') {
            const buttons = Array.from(event.currentTarget.querySelectorAll('button:not(:disabled)'))
            const first = buttons[0] as HTMLButtonElement | undefined
            const last = buttons.at(-1) as HTMLButtonElement | undefined
            if ((event.shiftKey && document.activeElement === first) ||
                (!event.shiftKey && document.activeElement === last) || !first) {
              event.preventDefault()
              ;(event.shiftKey ? last : first)?.focus()
            }
          }
        }}
      >
        <div className="flex items-center gap-2">
          <ShieldAlert className="size-5 shrink-0 text-cobalt" aria-hidden="true" />
          <h2 id={titleId} className="text-sm font-semibold text-fg">Do you trust this workspace?</h2>
        </div>
        <p className="mt-4 text-sm font-medium text-fg">{workspace.name}</p>
        <p className="mt-1 break-all font-mono text-[11px] text-fg-3">{workspace.path}</p>
        <p className="mt-4 text-xs leading-5 text-fg-2">
          Restricted Mode disables agent execution, terminals, plugin activation, and Git operations.
          You can still browse workspaces and view saved layouts. Only trust a workspace if you trust its contents.
        </p>
        {error && <p role="alert" className="mt-3 text-xs text-fail">{error}</p>}
        <div className="mt-5 flex flex-wrap justify-end gap-2">
          <button ref={stayButton} type="button" className="rounded-md border border-line px-3 py-1.5 text-xs text-fg hover:bg-white/[0.05]" onClick={onDismiss} disabled={pending}>
            Stay in Restricted Mode
          </button>
          <Btn variant="primary" disabled={pending || workspace.unavailable} onClick={() => void grantTrust()}>
            Trust Workspace
          </Btn>
        </div>
      </div>
    </div>
  )
}
