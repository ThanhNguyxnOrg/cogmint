import { useState } from 'react'
import { FolderOpen, FolderPlus, GitBranchPlus, Layers3, ShieldCheck, Trash2 } from 'lucide-react'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { WorktreeCard } from './WorktreeCard'
import { Btn } from '../ui/Primitives'

interface AttentionRailProps {
  width: number
  onAddProject: () => void
  onOpenWorkspaceFile: () => void
  onRemoveProject?: (projectId: string) => void
  onCreateWorktree: (projectId: string) => void
  onLaunchAgent: (workspaceId: string) => void
}

export function AttentionRail({
  width,
  onAddProject,
  onOpenWorkspaceFile,
  onRemoveProject,
  onCreateWorktree,
  onLaunchAgent,
}: AttentionRailProps) {
  const [unreadOnly, setUnreadOnly] = useState(false)
  const projects = useWorkspaceStore((s) => s.projects)
  const workspaces = useWorkspaceStore((s) => s.workspaces)
  const workspaceFileRoots = useWorkspaceStore((s) => s.workspaceFileRoots)
  const panesById = useWorkspaceStore((s) => s.panesById)
  const harnesses = useWorkspaceStore((s) => s.harnesses)
  const activeWorkspaceId = useWorkspaceStore((s) => s.activeWorkspaceId)
  const setActiveWorkspace = useWorkspaceStore((s) => s.setActiveWorkspace)
  const focusPane = useWorkspaceStore((s) => s.focusPane)

  const harnessesById = Object.fromEntries(harnesses.map((h) => [h.id, h]))
  const activeWorkspace = workspaces.find((w) => w.id === activeWorkspaceId)
  const activeProject = projects.find((p) => p.id === activeWorkspace?.projectId)
  const groupedIds = new Set(workspaceFileRoots.map((root) => root.projectId))
  const rootsByFile = new Map<string, typeof workspaceFileRoots>()
  for (const root of workspaceFileRoots) {
    const group = rootsByFile.get(root.sourcePath)
    if (group) group.push(root)
    else rootsByFile.set(root.sourcePath, [root])
  }
  const renderProject = (proj: (typeof projects)[number], label = proj.name) => {
    const projWorkspaces = workspaces.filter((w) => w.projectId === proj.id)
    return (
      <div key={proj.id} className="space-y-1">
        <div className="group flex items-center justify-between px-1.5">
          <span
            title={proj.rootPath}
            className="truncate text-[10px] font-semibold tracking-wider text-fg-3 uppercase"
          >
            {label}
          </span>
          <div className="flex shrink-0 items-center gap-0.5">
            {proj.isGitRepo && (
              <button
                type="button"
                title={`New Git worktree in ${label}`}
                onClick={() => onCreateWorktree(proj.id)}
                className="rounded p-0.5 text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
              >
                <GitBranchPlus className="size-3" />
              </button>
            )}
            {onRemoveProject && (
              <button
                type="button"
                title={`Remove ${label} from COGMINT`}
                onClick={() => onRemoveProject(proj.id)}
                className="rounded p-0.5 text-fg-3 opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100 focus-visible:opacity-100 hover:bg-white/[0.06] hover:text-fail cursor-pointer"
              >
                <Trash2 className="size-3" />
              </button>
            )}
          </div>
        </div>
        {projWorkspaces.map((ws) => (
          <WorktreeCard
            key={ws.id}
            workspace={ws}
            panes={Object.values(panesById).filter((p) => p.workspaceId === ws.id)}
            harnessesById={harnessesById}
            isActive={ws.id === activeWorkspaceId}
            isOnlyCard={projWorkspaces.length === 1}
            unreadOnly={unreadOnly}
            onSelectWorkspace={() => setActiveWorkspace(ws.id)}
            onSelectPane={(paneId) => focusPane(paneId)}
            onLaunchAgent={() => onLaunchAgent(ws.id)}
          />
        ))}
      </div>
    )
  }

  return (
    <aside
      aria-label="Project workspaces"
      style={{ width }}
      className="flex h-full shrink-0 flex-col border-r border-line bg-rail"
    >
      <div className="panel-heading">
        <span className="flex items-center gap-2 text-[11px] font-medium text-fg-2">
          Workspaces
          <span className="rounded bg-white/[0.04] px-1.5 font-mono text-[10px] text-fg-3">{workspaces.length}</span>
        </span>
        <div className="flex items-center gap-1">
          <button
            type="button"
            onClick={() => setUnreadOnly((v) => !v)}
            aria-pressed={unreadOnly}
            className={`rounded px-1.5 py-0.5 text-[10px] font-medium transition-colors cursor-pointer ${
              unreadOnly
                ? 'bg-attn/15 text-attn ring-1 ring-attn/30'
                : 'text-fg-3 hover:bg-white/[0.05] hover:text-fg-2'
            }`}
          >
            Unread
          </button>
          <button
            type="button"
            title="Open Workspace File"
            onClick={onOpenWorkspaceFile}
            className="rounded p-1 text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
          >
            <Layers3 className="size-3.5" />
          </button>
          <button
            type="button"
            title="Add project directory"
            onClick={onAddProject}
            className="rounded p-1 text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
          >
            <FolderPlus className="size-3.5" />
          </button>
        </div>
      </div>

      <div className="min-h-0 flex-1 space-y-5 overflow-y-auto p-3">
        {projects.length === 0 ? (
          <div className="px-2 py-6">
            <FolderOpen className="mb-4 size-5 text-fg-3" />
            <p className="text-xs font-medium text-fg-2">No projects yet</p>
            <p className="mt-2 text-[11px] leading-5 text-fg-3">
              Your repositories and worktrees will appear here.
            </p>
            <Btn
              variant="secondary"
              onClick={onAddProject}
              className="mt-4 h-8"
            >
              <FolderPlus className="size-3" />
              Add Project
            </Btn>
          </div>
        ) : (
          <>
            {[...rootsByFile].map(([sourcePath, roots]) => (
              <section key={sourcePath} className="space-y-2 border-l border-line pl-2">
                <h2 title={sourcePath} className="flex items-center gap-1.5 text-[11px] font-medium text-fg-2">
                  <Layers3 className="size-3 shrink-0" />
                  <span className="truncate">{sourcePath.split(/[\\/]/).at(-1)?.replace(/\.code-workspace$/, '')}</span>
                </h2>
                {roots.map((root) => {
                  const project = projects.find((p) => p.id === root.projectId)
                  return project ? renderProject(project, root.label) : null
                })}
              </section>
            ))}
            {projects.filter((proj) => !groupedIds.has(proj.id)).map((proj) => renderProject(proj))}
          </>
        )}
      </div>

      {activeProject?.isGitRepo && (
        <div className="border-t border-line p-2">
          <button
            type="button"
            onClick={() => onCreateWorktree(activeProject.id)}
            className="flex w-full items-center justify-center gap-1.5 rounded-md border border-line bg-white/[0.02] py-1.5 text-[11px] font-medium text-fg-2 hover:bg-hover hover:text-fg cursor-pointer"
          >
            <GitBranchPlus className="size-3.5" />
            New Worktree
          </button>
        </div>
      )}
      <div className="flex shrink-0 items-center gap-2 border-t border-line px-4 py-3 text-[10px] text-fg-3">
        <ShieldCheck className="size-3 text-mint" /> Local workspace
        <span className="ml-auto size-1.5 rounded-full bg-mint" aria-hidden="true" />
      </div>
    </aside>
  )
}
