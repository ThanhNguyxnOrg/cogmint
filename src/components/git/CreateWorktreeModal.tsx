import { useState } from 'react'
import { AlertTriangle, GitBranchPlus, X } from 'lucide-react'
import type { WorktreeRecoveryReport } from '../../types/ipc'
import { createWorktree } from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { Btn } from '../ui/Primitives'

interface CreateWorktreeModalProps {
  sourceWorkspaceId: string | null
  onClose: () => void
  onTrust: (workspaceId: string) => void
}

export function CreateWorktreeModal({ sourceWorkspaceId, onClose, onTrust }: CreateWorktreeModalProps) {
  const projects = useWorkspaceStore((s) => s.projects)
  const workspaces = useWorkspaceStore((s) => s.workspaces)
  const workspaceFileRoots = useWorkspaceStore((s) => s.workspaceFileRoots)
  const addWorkspace = useWorkspaceStore((s) => s.addWorkspace)

  const [selectedProjectId, setSelectedProjectId] = useState<string | null>(null)
  const initialSource = workspaces.find((ws) => ws.id === sourceWorkspaceId)
  const targetProjectId = selectedProjectId ?? initialSource?.projectId
  const workspaceRoot = workspaceFileRoots.find((root) => root.projectId === targetProjectId)
  const [branch, setBranch] = useState('')
  const defaultBaseRef = workspaceRoot?.settings.worktreeBaseRef || 'main'
  const [baseRef, setBaseRef] = useState<string | null>(null)
  const [targetDir, setTargetDir] = useState('')
  const [submitting, setSubmitting] = useState(false)
  const [recovery, setRecovery] = useState<WorktreeRecoveryReport | null>(null)
  const [error, setError] = useState<string | null>(null)

  const project = projects.find((p) => p.id === targetProjectId)
  if (!project) return null
  const source = project.id === initialSource?.projectId ? initialSource : workspaces.find((ws) =>
    ws.projectId === project.id && ws.path === project.rootPath && ws.isGitRepo)
  if (!source || source.unavailable) return null
  const rootChoices = workspaceRoot ? workspaceFileRoots.filter((root) => {
    if (root.sourcePath !== workspaceRoot.sourcePath) return false
    if (root.projectId === project.id) return true
    const candidate = projects.find((p) => p.id === root.projectId)
    return candidate?.isGitRepo && workspaces.some((ws) =>
      ws.projectId === candidate.id && ws.path === candidate.rootPath && !ws.unavailable)
  }) : []

  const submit = async () => {
    if (!source.trusted || !branch.trim()) return
    setSubmitting(true)
    setRecovery(null)
    setError(null)
    try {
      const res = await createWorktree(project.id, {
        repoRoot: source.path,
        branch: branch.trim(),
        baseRef: (baseRef ?? defaultBaseRef).trim() || null,
        targetDir: targetDir.trim() || null,
      })
      if (res.ok && res.workspace) {
        addWorkspace(res.workspace)
        setBranch('')
        setTargetDir('')
        onClose()
      } else if (res.recovery) {
        setRecovery(res.recovery)
      }
    } catch (cause) {
      const message = (cause as { message?: string } | null)?.message
      setError(message || 'Could not create a worktree.')
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-[2px]"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose()
      }}
    >
      <div className="w-full max-w-md animate-modal-in rounded-lg border border-line-strong bg-raised shadow-2xl">
        <div className="flex items-center justify-between border-b border-line px-4 py-3">
          <div className="flex items-center gap-2">
            <GitBranchPlus className="size-4 text-cobalt" />
            <h2 className="text-[13px] font-semibold text-fg">
              New Worktree — {workspaceRoot?.label ?? project.name}
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded p-1 text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
          >
            <X className="size-4" />
          </button>
        </div>

        <div className="space-y-3 p-4">
          {rootChoices.length > 1 && (
            <label className="block space-y-1">
              <span className="text-[10px] font-medium text-fg-2">Repository root</span>
              <select
                value={project.id}
                disabled={submitting}
                onChange={(event) => {
                  setSelectedProjectId(event.target.value)
                  setBaseRef(null)
                  setTargetDir('')
                  setRecovery(null)
                }}
                className="w-full appearance-none rounded-md border border-line bg-sunken px-2.5 py-1.5 text-[12px] text-fg [color-scheme:dark]"
              >
                {rootChoices.map((root) => <option key={root.projectId} value={root.projectId}>{root.label}</option>)}
              </select>
            </label>
          )}
          <p className="break-all text-[11px] text-fg-2">Source: {source.path}</p>
          {!source.trusted && (
            <Btn variant="ghost" onClick={() => onTrust(source.id)}>Trust Workspace</Btn>
          )}
          <label className="block space-y-1">
            <span className="text-[10px] font-medium text-fg-2">Branch Name</span>
            <input
              autoFocus
              value={branch}
              onChange={(e) => setBranch(e.target.value)}
              placeholder="feat/parallel-agents"
              className="w-full rounded-md border border-line bg-sunken px-2.5 py-1.5 font-mono text-[12px] text-fg placeholder:text-fg-3 focus:border-cobalt focus:outline-none"
            />
          </label>

          <label className="block space-y-1">
            <span className="text-[10px] font-medium text-fg-2">Base Ref</span>
            <input
              value={baseRef ?? defaultBaseRef}
              onChange={(e) => setBaseRef(e.target.value)}
              placeholder="main"
              className="w-full rounded-md border border-line bg-sunken px-2.5 py-1.5 font-mono text-[12px] text-fg"
            />
          </label>

          <label className="block space-y-1">
            <span className="text-[10px] font-medium text-fg-2">
              Target Directory (optional — defaults to sibling folder)
            </span>
            <input
              value={targetDir}
              onChange={(e) => setTargetDir(e.target.value)}
              placeholder="Auto-generated sibling directory"
              className="w-full rounded-md border border-line bg-sunken px-2.5 py-1.5 font-mono text-[11px] text-fg placeholder:text-fg-3"
            />
          </label>

          <p className="text-[10px] leading-relaxed text-fg-3">
            <code className="font-mono text-fg-2">.worktreeinclude</code> lines are
            <code className="mx-1 font-mono text-fg-2">{"<path> [copy|symlink]"}</code> —
            <em>copy</em> (default) duplicates the file, <em>symlink</em> links back to the repo
            copy (near-free for <code className="font-mono">node_modules</code>). Entries stay
            inside the repo and are capped at 200.
          </p>

          {error && <p role="alert" className="text-[11px] text-fail">{error}</p>}
          {recovery && (
            <div className="rounded-md border border-attn/40 bg-attn/10 p-3 text-[11px] text-attn">
              <div className="flex items-center gap-1.5 font-semibold">
                <AlertTriangle className="size-3.5" />
                Worktree Not Created (Safe Recovery)
              </div>
              <p className="mt-1 text-fg-2">{recovery.message}</p>
              <div className="mt-2 flex gap-3 font-mono text-[10px] text-fg-3">
                <span>branch_exists: {String(recovery.branchExists)}</span>
                <span>dir_exists: {String(recovery.dirExists)}</span>
                <span>registered: {String(recovery.registered)}</span>
              </div>
            </div>
          )}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-line px-4 py-3">
          <Btn variant="ghost" onClick={onClose}>
            Cancel
          </Btn>
          <Btn variant="primary" disabled={!source.trusted || !branch.trim() || submitting} onClick={() => void submit()}>
            {submitting ? 'Creating...' : 'Create Worktree'}
          </Btn>
        </div>
      </div>
    </div>
  )
}
