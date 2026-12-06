import { useRef } from 'react'
import { AlertTriangle, ChevronRight, GitBranch, Plus, TerminalSquare } from 'lucide-react'
import type { HarnessSpec } from '../../types/ipc'
import type { SplitDirection, SplitNode, WorkspaceRecord } from '../../types/workspace'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { killPty } from '../../lib/tauri'
import { Btn, Kbd } from '../ui/Primitives'
import { WorkspaceWelcome } from './WorkspaceWelcome'
import { ResizeHandle } from '../ui/ResizeHandle'
import { PaneTabBar } from './PaneTabBar'
import { TerminalPane } from './TerminalPane'
import { RestrictedWorkspaceNotice } from '../layout/WorkspaceTrustBanner'

interface SplitStageProps {
  workspace: WorkspaceRecord | null
  projectName?: string
  onAddProject: () => void
  onTrust: (workspaceId: string) => void
  onOpenDesign: () => void
  onLaunchAgent: (workspaceId: string, splitDirection?: SplitDirection, leafId?: string) => void
}

function SplitTreeView({
  node,
  workspace,
  harnessesById,
  onTrust,
  onLaunchAgent,
  onOpenDesign,
}: {
  node: SplitNode
  workspace: WorkspaceRecord
  harnessesById: Record<string, HarnessSpec>
  onTrust: (workspaceId: string) => void
  onLaunchAgent: (workspaceId: string, splitDirection?: SplitDirection, leafId?: string) => void
  onOpenDesign: () => void
}) {
  const panesById = useWorkspaceStore((s) => s.panesById)
  const focusedLeafId = useWorkspaceStore((s) => s.focusedLeafId)
  const setFocusedLeaf = useWorkspaceStore((s) => s.setFocusedLeaf)
  const focusPane = useWorkspaceStore((s) => s.focusPane)
  const closePane = useWorkspaceStore((s) => s.closePane)
  const togglePinPane = useWorkspaceStore((s) => s.togglePinPane)
  const reorderTab = useWorkspaceStore((s) => s.reorderTab)
  const resizeSplit = useWorkspaceStore((s) => s.resizeSplit)
  const containerRef = useRef<HTMLDivElement | null>(null)

  if (node.type === 'split') {
    const isRow = node.direction === 'vertical'
    const firstPct = `${(node.ratio * 100).toFixed(2)}%`
    const secondPct = `${((1 - node.ratio) * 100).toFixed(2)}%`
    return (
      <div
        ref={containerRef}
        className={`flex h-full w-full min-h-0 min-w-0 ${isRow ? 'flex-row' : 'flex-col'}`}
      >
        <div style={isRow ? { width: firstPct } : { height: firstPct }} className="min-h-0 min-w-0">
          <SplitTreeView
            node={node.first}
            workspace={workspace}
            harnessesById={harnessesById}
            onTrust={onTrust}
            onLaunchAgent={onLaunchAgent}
            onOpenDesign={onOpenDesign}
          />
        </div>
        <ResizeHandle
          orientation={isRow ? 'vertical' : 'horizontal'}
          ariaLabel={isRow ? 'Resize vertical split' : 'Resize horizontal split'}
          onDragDelta={(deltaPx) => {
            const el = containerRef.current
            if (!el) return
            const total = isRow ? el.clientWidth : el.clientHeight
            if (total <= 0) return
            resizeSplit(workspace.id, node.id, node.ratio + deltaPx / total)
          }}
          onReset={() => resizeSplit(workspace.id, node.id, 0.5)}
        />
        <div
          style={isRow ? { width: secondPct } : { height: secondPct }}
          className="min-h-0 min-w-0"
        >
          <SplitTreeView
            node={node.second}
            workspace={workspace}
            harnessesById={harnessesById}
            onTrust={onTrust}
            onLaunchAgent={onLaunchAgent}
            onOpenDesign={onOpenDesign}
          />
        </div>
      </div>
    )
  }

  const leafPanes = node.paneIds
    .map((id) => panesById[id])
    .filter((p): p is NonNullable<typeof p> => Boolean(p))
  const activePane = leafPanes.find((p) => p.id === node.activePaneId) ?? leafPanes[0] ?? null
  const isFocused = focusedLeafId === node.id

  return (
    <div
      className="flex h-full w-full min-h-0 min-w-0 flex-col bg-sunken"
      onMouseDown={() => setFocusedLeaf(node.id)}
      onFocus={() => setFocusedLeaf(node.id)}
    >
      <PaneTabBar
        panes={leafPanes}
        activePaneId={activePane?.id ?? null}
        harnessesById={harnessesById}
        isFocused={isFocused}
        onSelectTab={(paneId) => focusPane(paneId)}
        onCloseTab={(paneId) => {
          void killPty(paneId)
          closePane(paneId)
        }}
        onTogglePin={(paneId) => togglePinPane(paneId)}
        onReorderTab={(fromIdx, toIdx) => reorderTab(workspace.id, node.id, fromIdx, toIdx)}
        onLaunchTab={() => onLaunchAgent(workspace.id, undefined, node.id)}
        onOpenDesign={onOpenDesign}
        onSplit={(dir) => onLaunchAgent(workspace.id, dir, node.id)}
      />
      <div className="relative min-h-0 flex-1 overflow-hidden">
        {leafPanes.length === 0 ? (
          <div className="flex h-full items-center justify-center text-fg-3">No active pane</div>
        ) : (
          leafPanes.map((pane) => {
            const isVisible = pane.id === activePane?.id
            return (
              <div
                key={pane.id}
                className={isVisible ? 'h-full w-full' : 'hidden h-full w-full'}
              >
                <TerminalPane
                  pane={pane}
                  workspace={workspace}
                  harness={harnessesById[pane.harnessId]}
                  onTrust={() => onTrust(workspace.id)}
                />
              </div>
            )
          })
        )}
      </div>
    </div>
  )
}

export function SplitStage({ workspace, projectName, onAddProject, onLaunchAgent, onTrust, onOpenDesign }: SplitStageProps) {
  const treesByWorkspaceId = useWorkspaceStore((s) => s.treesByWorkspaceId)
  const harnesses = useWorkspaceStore((s) => s.harnesses)
  const harnessesById = Object.fromEntries(harnesses.map((h) => [h.id, h]))

  if (!workspace) {
    return <WorkspaceWelcome onAddProject={onAddProject} />
  }

  if (workspace.unavailable) {
    return (
      <div className="flex h-full flex-1 flex-col items-center justify-center bg-sunken p-8 text-center">
        <AlertTriangle className="size-8 text-attn" />
        <h2 className="mt-3 text-[13px] font-semibold text-fg">
          Workspace Directory Unavailable
        </h2>
        <p className="mt-1 max-w-md font-mono text-[11px] text-fg-3">{workspace.path}</p>
        <p className="mt-2 max-w-md text-[11px] text-fg-2">
          This directory was moved or deleted outside COGMINT. Your session journal was preserved safely.
        </p>
      </div>
    )
  }

  const tree = treesByWorkspaceId[workspace.id] ?? null
  if (!tree && !workspace.trusted) {
    return (
      <div className="h-full min-w-0 flex-1 bg-sunken">
        <RestrictedWorkspaceNotice onTrust={() => onTrust(workspace.id)}>
          Trust this workspace before starting an agent or opening a terminal.
        </RestrictedWorkspaceNotice>
      </div>
    )
  }
  if (!tree) {
    return (
      <div className="flex h-full min-w-0 flex-1 flex-col bg-canvas">
        <div className="panel-heading gap-2 text-[11px] text-fg-3">
          <span className="truncate">{projectName ?? 'Workspace'}</span><ChevronRight className="mr-auto size-3 shrink-0" />
          <span className="flex min-w-0 items-center gap-1.5 truncate font-mono"><GitBranch className="size-3 shrink-0" />{workspace.branch ?? workspace.name}</span>
        </div>
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center overflow-y-auto p-8 text-center">
        <span className="inline-flex size-14 shrink-0 items-center justify-center rounded-2xl border border-line-strong bg-raised"><TerminalSquare className="size-6 text-mint" /></span>
        <p className="mt-6 text-[10px] tracking-[0.16em] text-fg-3 uppercase">Ready for your first agent</p>
        <h2 className="mt-2 max-w-full truncate text-2xl font-semibold tracking-tight text-fg">
          {workspace.branch ?? workspace.name}
        </h2>
        <p className="mt-2 max-w-full break-all font-mono text-[11px] text-fg-3">{workspace.path}</p>
        <p className="mt-5 max-w-xs text-xs leading-5 text-fg-2">Choose a CLI harness to start a session in this workspace.</p>
        <Btn
          variant="primary"
          className="mt-6 h-10 px-4 text-xs"
          onClick={() => onLaunchAgent(workspace.id)}
        >
          <Plus className="size-3.5" />
          Launch CLI Harness
        </Btn>
        <span className="mt-4 inline-flex items-center gap-2 text-[10px] text-fg-3"><Kbd keys="⌘T" /> New agent</span>
        <Btn variant="ghost" className="mt-2" onClick={onOpenDesign}>Open Design Mode</Btn>
        </div>
      </div>
    )
  }

  return (
    <div className="h-full min-h-0 min-w-0 flex-1 overflow-hidden">
      <SplitTreeView
        node={tree}
        workspace={workspace}
        harnessesById={harnessesById}
        onTrust={onTrust}
        onLaunchAgent={onLaunchAgent}
        onOpenDesign={onOpenDesign}
      />
    </div>
  )
}
