import { useCallback, useEffect, useRef, useState } from 'react'
import {
  AlertTriangle,
  Check,
  ExternalLink,
  Folder,
  GitMerge,
  ListTree,
  RefreshCw,
} from 'lucide-react'
import type { FileDiffResult, GitStatusSummary, MergePreview } from '../../types/ipc'
import type { SplitNode, WorkspaceRecord } from '../../types/workspace'
import {
  commitChanges,
  generateRepoMap,
  getFileDiff,
  getGitStatus,
  getMergePreview,
  onWorkspaceDirty,
  openInEditorAuto,
  stageFiles,
  unstageFiles,
  writePty,
} from '../../lib/tauri'
import { pasteIntoPane } from '../../lib/terminalPaste'
import { firstLeafId } from '../../lib/splitTree'
import { useSettingsStore } from '../../stores/useSettingsStore'
import { Btn } from '../ui/Primitives'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { UnifiedDiffView } from './UnifiedDiffView'
import { RestrictedWorkspaceNotice } from '../layout/WorkspaceTrustBanner'

interface ChangesDrawerProps {
  workspace: WorkspaceRecord | null
  width?: number
  onTrust?: () => void
}

const STATUS_COLORS: Record<string, string> = {
  M: 'text-attn',
  A: 'text-done',
  D: 'text-fail',
  '?': 'text-fg-3',
}

function activePaneInLeaf(node: SplitNode, leafId: string): string | null {
  if (node.type === 'leaf') return node.id === leafId ? node.activePaneId : null
  return activePaneInLeaf(node.first, leafId) ?? activePaneInLeaf(node.second, leafId)
}

function steerablePaneId(workspace: WorkspaceRecord | null, state: ReturnType<typeof useWorkspaceStore.getState>) {
  if (!workspace || !state.focusedLeafId) return null
  const tree = state.treesByWorkspaceId[workspace.id]
  const paneId = tree ? activePaneInLeaf(tree, state.focusedLeafId) : null
  const pane = paneId ? state.panesById[paneId] : null
  if (!pane || pane.workspaceId !== workspace.id || pane.overrideProgram || pane.skipDefaultArgs) return null
  if (pane.attentionState !== 'working' && pane.attentionState !== 'idle') return null
  const harness = state.harnesses.find((h) => h.id === pane.harnessId)
  return harness?.isBuiltin && Boolean(harness.command.trim()) ? pane.id : null
}

export function ChangesDrawer({ workspace, width = 340, onTrust }: ChangesDrawerProps) {
  if (workspace && !workspace.trusted) {
    return (
      <aside style={{ width }} className="flex h-full shrink-0 flex-col border-l border-line bg-rail">
        <RestrictedWorkspaceNotice onTrust={onTrust}>
          Trust this workspace to view Git changes, diffs, and repository maps.
        </RestrictedWorkspaceNotice>
      </aside>
    )
  }
  return <TrustedChangesDrawer key={workspace?.id} workspace={workspace} width={width} />
}

function TrustedChangesDrawer({ workspace, width = 340 }: ChangesDrawerProps) {
  const active = useRef(false)
  useEffect(() => {
    active.current = true
    return () => { active.current = false }
  }, [])
  const workspacePathPaneId = useWorkspaceStore((st) => {
    const tree = workspace && st.treesByWorkspaceId[workspace.id]
    if (!tree) return null
    return activePaneInLeaf(tree, st.focusedLeafId ?? '') ?? activePaneInLeaf(tree, firstLeafId(tree))
  })

  const [mapBusy, setMapBusy] = useState(false)
  const [mapNotice, setMapNotice] = useState<string | null>(null)

  const injectRepoMap = useCallback(
    async (paneId: string) => {
      if (!workspace) return
      setMapBusy(true)
      setMapNotice(null)
      try {
        const map = await generateRepoMap(workspace.path, 2000)
        if (!active.current) return
        const pasted = await pasteIntoPane(paneId, `Here is a map of this repository:\n\n${map.trimEnd()}`)
        setMapNotice(pasted
          ? 'Repo map pasted into the pane. Review and submit it there.'
          : 'Open an input prompt that supports bracketed paste in the active pane.')
      } catch (err) {
        setMapNotice(err instanceof Error ? err.message : String(err))
      } finally {
        setMapBusy(false)
      }
    },
    [workspace],
  )
  const activePaneId = useWorkspaceStore((state) => steerablePaneId(workspace, state))

  const editorPreset = useSettingsStore((s) => s.editorPreset)
  const [status, setStatus] = useState<GitStatusSummary | null>(null)
  const [statusError, setStatusError] = useState<string | null>(null)
  const [mergePreview, setMergePreview] = useState<MergePreview | null>(null)
  const [selectedPath, setSelectedPath] = useState<string | null>(null)
  const [diff, setDiff] = useState<{ file: FileDiffResult; staged: boolean } | null>(null)
  const diffRequest = useRef(0)
  const [loadingDiff, setLoadingDiff] = useState(false)
  const [commitMsg, setCommitMsg] = useState('')
  const [committing, setCommitting] = useState(false)

  const refresh = useCallback(async () => {
    if (!active.current) return
    if (!workspace || !workspace.isGitRepo || workspace.unavailable) {
      setStatus(null)
      setMergePreview(null)
      setDiff(null)
      return
    }
    let nextStatus: GitStatusSummary
    try {
      nextStatus = await getGitStatus(workspace.path)
    } catch (error) {
      if (!active.current) return
      const message = (error as { message?: string } | null)?.message
      setStatusError(message || 'Could not load Git status.')
      diffRequest.current += 1
      setStatus(null)
      setMergePreview(null)
      setDiff(null)
      setSelectedPath(null)
      setLoadingDiff(false)
      return
    }
    if (!active.current) return
    setStatusError(null)
    setStatus(nextStatus)
    if (nextStatus.branch && nextStatus.branch !== 'main') {
      try {
        const preview = await getMergePreview(workspace.path, 'main')
        setMergePreview(preview)
      } catch {
        setMergePreview(null)
      }
    } else {
      setMergePreview(null)
    }
  }, [workspace])

  useEffect(() => {
    diffRequest.current += 1
    setSelectedPath(null)
    setDiff(null)
    setLoadingDiff(false)
    void refresh()
  }, [refresh])

  useEffect(() => {
    if (!workspace || !workspace.isGitRepo) return
    let unlisten: (() => void) | null = null
    let cancelled = false
    void onWorkspaceDirty((dirtyId) => {
      if (dirtyId === workspace.id) {
        void refresh()
      }
    }).then((fn) => {
      if (cancelled) fn()
      else unlisten = fn
    })
    return () => {
      cancelled = true
      unlisten?.()
    }
  }, [workspace, refresh])

  const loadDiff = async (path: string, staged: boolean) => {
    if (!workspace) return
    const request = ++diffRequest.current
    setSelectedPath(path)
    setLoadingDiff(true)
    try {
      const res = await getFileDiff(workspace.path, path, staged)
      if (diffRequest.current === request) setDiff({ file: res, staged })
    } finally {
      if (diffRequest.current === request) setLoadingDiff(false)
    }
  }

  const handleToggleStage = async (path: string, currentlyStaged: boolean) => {
    if (!workspace) return
    if (currentlyStaged) {
      await unstageFiles(workspace.path, [path])
    } else {
      await stageFiles(workspace.path, [path])
    }
    await refresh()
  }

  const handleCommit = async () => {
    if (!workspace || !commitMsg.trim() || !status?.changes.length) return
    setCommitting(true)
    try {
      await stageFiles(workspace.path, [])
      if (!active.current) return
      await commitChanges(workspace.path, commitMsg.trim())
      setCommitMsg('')
      setDiff(null)
      setSelectedPath(null)
      await refresh()
    } finally {
      setCommitting(false)
    }
  }

  if (!workspace) {
    return (
      <aside
        style={{ width }}
        className="flex h-full shrink-0 flex-col items-center justify-center border-l border-line bg-rail p-4 text-center text-[11px] text-fg-3"
      >
        No workspace selected
      </aside>
    )
  }

  if (!workspace.isGitRepo) {
    return (
      <aside
        style={{ width }}
        className="flex h-full shrink-0 flex-col items-center justify-center border-l border-line bg-rail p-6 text-center"
      >
        <Folder className="size-6 text-fg-3" />
        <p className="mt-2 text-[12px] font-medium text-fg">Not a Git repository</p>
        <p className="mt-1 text-[11px] text-fg-3">
          Git status, diffs, and worktrees are disabled for plain folders.
        </p>
      </aside>
    )
  }

  const changes = status?.changes ?? []

  return (
    <aside
      style={{ width }}
      className="flex h-full shrink-0 flex-col border-l border-line bg-rail"
    >
      <div className="panel-heading">
        <span className="text-[11px] font-medium text-fg-2">
          Changes ({changes.length})
        </span>
        <button
          type="button"
          title="Refresh Git status"
          onClick={() => void refresh()}
          className="rounded p-1 text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
        >
          <RefreshCw className="size-3" />
        </button>
      </div>

      {mergePreview && (
        <div
          className={`flex items-center justify-between border-b border-line px-3 py-1.5 font-mono text-[10px] ${
            mergePreview.hasConflicts ? 'bg-fail/10 text-fail' : 'bg-done/10 text-done'
          }`}
        >
          <span className="inline-flex items-center gap-1.5">
            {mergePreview.hasConflicts ? (
              <AlertTriangle className="size-3" />
            ) : (
              <GitMerge className="size-3" />
            )}
            ↑{mergePreview.ahead} ↓{mergePreview.behind} vs {mergePreview.baseBranch}
          </span>
          <span>
            {mergePreview.hasConflicts
              ? `${mergePreview.conflictingFiles.length} conflicts`
              : 'Clean merge'}
          </span>
        </div>
      )}

      <div className="max-h-52 overflow-y-auto p-1.5">
        {statusError ? (
          <p role="alert" className="px-2 py-3 text-[11px] text-fail">{statusError}</p>
        ) : changes.length === 0 ? (
          <div className="py-6 text-center text-[11px] text-fg-3">Working tree clean</div>
        ) : (
          changes.map((c) => {
            const active = selectedPath === c.path
            return (
              <div
                key={c.path}
                onClick={() => void loadDiff(c.path, c.staged)}
                className={`group flex items-center gap-2 rounded px-2 py-1 text-[11px] cursor-pointer ${
                  active ? 'bg-cobalt/15 text-fg' : 'text-fg-2 hover:bg-white/[0.04]'
                }`}
              >
                <input
                  type="checkbox"
                  checked={c.staged}
                  onClick={(e) => e.stopPropagation()}
                  onChange={() => void handleToggleStage(c.path, c.staged)}
                  className="size-3 accent-cobalt"
                />
                <span
                  className={`w-3 shrink-0 font-mono text-[10px] font-semibold ${
                    STATUS_COLORS[c.status] ?? 'text-fg-3'
                  }`}
                >
                  {c.status}
                </span>
                <span className="min-w-0 flex-1 truncate font-mono text-[11px]">{c.path}</span>
                <button
                  type="button"
                  title="Open in external editor"
                  onClick={(e) => {
                    e.stopPropagation()
                    void openInEditorAuto(editorPreset, `${workspace.path}/${c.path}`)
                  }}
                  className="rounded p-0.5 text-fg-3 opacity-0 hover:bg-white/[0.08] hover:text-fg group-hover:opacity-100 cursor-pointer"
                >
                  <ExternalLink className="size-3" />
                </button>
              </div>
            )
          })
        )}
      </div>

      <div className="flex items-center gap-2 border-b border-line bg-rail/60 px-2.5 py-1.5">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">Repo map</span>
        <span className="text-[10px] text-fg-3">
          Ranked files and symbols, pasted into the active pane without submitting
        </span>
        <div className="ml-auto flex items-center gap-1.5">
          {mapNotice && <span className="text-[10px] text-fg-2">{mapNotice}</span>}
          <Btn
            variant="ghost"
            disabled={mapBusy || !workspacePathPaneId}
            onClick={() => workspacePathPaneId && void injectRepoMap(workspacePathPaneId)}
          >
            <ListTree className="size-3" />
            {mapBusy ? 'Building…' : 'Paste into pane'}
          </Btn>
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-hidden">
        <UnifiedDiffView
          key={JSON.stringify([workspace.id, selectedPath, diff?.staged])}
          diff={diff?.file ?? null}
          staged={diff?.staged}
          loading={loadingDiff}
          onSteer={activePaneId ? async (prompt) => {
            if (steerablePaneId(workspace, useWorkspaceStore.getState()) !== activePaneId) {
              throw new Error('The focused agent is not accepting steering.')
            }
            await writePty(activePaneId, prompt)
          } : undefined}
          onOpenExternal={() => {
            if (selectedPath) {
              void openInEditorAuto(editorPreset, `${workspace.path}/${selectedPath}`)
            }
          }}
        />
      </div>

      <div className="border-t border-line bg-rail p-2">
        <div className="flex gap-1.5">
          <input
            value={commitMsg}
            onChange={(e) => setCommitMsg(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
                void handleCommit()
              }
            }}
            placeholder="Quick commit message..."
            className="min-w-0 flex-1 rounded-md border border-line bg-sunken px-2 py-1 text-[11px] text-fg placeholder:text-fg-3 focus:border-cobalt focus:outline-none"
          />
          <Btn
            variant="primary"
            disabled={!commitMsg.trim() || changes.length === 0 || committing}
            onClick={() => void handleCommit()}
          >
            <Check className="size-3" />
            Commit
          </Btn>
        </div>
      </div>
    </aside>
  )
}
