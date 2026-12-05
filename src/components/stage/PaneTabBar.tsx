import { useEffect, useRef, useState } from 'react'
import { Columns2, Crosshair, Pin, Plus, Rows2, X } from 'lucide-react'
import { writePty } from '../../lib/tauri'
import type { HarnessSpec } from '../../types/ipc'
import type { PaneRuntimeState, SplitDirection } from '../../types/workspace'
import { HarnessGlyph, StatusDot } from '../ui/Primitives'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import type { QueuedPrompt } from '../../stores/useWorkspaceStore'

interface PaneTabBarProps {
  panes: PaneRuntimeState[]
  activePaneId: string | null
  harnessesById: Record<string, HarnessSpec>
  isFocused: boolean
  onSelectTab: (paneId: string) => void
  onCloseTab: (paneId: string) => void
  onTogglePin: (paneId: string) => void
  onReorderTab?: (fromIdx: number, toIdx: number) => void
  onLaunchTab: () => void
  onOpenDesign?: () => void
  onSplit: (dir: SplitDirection) => void
}

const EMPTY_QUEUE: QueuedPrompt[] = []

export function PaneTabBar({
  panes,
  activePaneId,
  harnessesById,
  isFocused,
  onSelectTab,
  onCloseTab,
  onTogglePin,
  onReorderTab,
  onLaunchTab,
  onOpenDesign,
  onSplit,
}: PaneTabBarProps) {
  const [dragIdx, setDragIdx] = useState<number | null>(null)
  const [overIdx, setOverIdx] = useState<number | null>(null)

  const queuedMap = useWorkspaceStore((s) => s.queuedPrompts)
  const queued = (activePaneId ? queuedMap[activePaneId] : undefined) ?? EMPTY_QUEUE
  const enqueuePrompt = useWorkspaceStore((s) => s.enqueuePrompt)
  const clearPromptQueue = useWorkspaceStore((s) => s.clearPromptQueue)
  const activeState = panes.find((p) => p.id === activePaneId)?.attentionState
  const [sending, setSending] = useState(false)
  const sendingRef = useRef(false)
  const [failedPaneId, setFailedPaneId] = useState<string | null>(null)
  const canSend = activeState === 'idle' || activeState === 'working'
  const sendNext = async () => {
    if (!activePaneId || !canSend || sendingRef.current) return
    const { queuedPrompts, dequeuePrompt } = useWorkspaceStore.getState()
    const prompt = queuedPrompts[activePaneId]?.[0]
    if (!prompt) return
    sendingRef.current = true
    setSending(true)
    setFailedPaneId(null)
    try {
      await writePty(activePaneId, `${prompt.text}\r`)
      dequeuePrompt(activePaneId, prompt.id)
    } catch {
      setFailedPaneId(activePaneId)
    } finally {
      sendingRef.current = false
      setSending(false)
    }
  }
  const [drafts, setDrafts] = useState<Record<string, string>>({})
  const [openComposers, setOpenComposers] = useState<Record<string, boolean>>({})
  const composerOpen = activePaneId ? openComposers[activePaneId] ?? false : false
  const setComposerOpen = (open: boolean) => {
    if (activePaneId) setOpenComposers((current) => ({ ...current, [activePaneId]: open }))
  }
  const draft = activePaneId ? drafts[activePaneId] : undefined
  const setDraft = (value: string | undefined) => {
    if (!activePaneId) return
    setDrafts((current) => {
      const next = { ...current }
      if (value === undefined) delete next[activePaneId]
      else next[activePaneId] = value
      return next
    })
  }
  const composerRef = useRef<HTMLInputElement>(null)

  useEffect(() => {
    if (composerOpen) composerRef.current?.focus()
  }, [activePaneId, composerOpen])

  return (
    <div
      className={`flex h-10 shrink-0 items-center justify-between border-b px-2 ${
        isFocused ? 'border-line-strong bg-raised' : 'border-line bg-rail'
      }`}
    >
      <div className="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto">
        {panes.map((pane, idx) => {
          const active = pane.id === activePaneId
          return (
            <div
              key={pane.id}
              draggable={Boolean(onReorderTab)}
              onDragStart={() => setDragIdx(idx)}
              onDragOver={(e) => {
                if (dragIdx === null) return
                e.preventDefault()
                setOverIdx(idx)
              }}
              onDragLeave={() => {
                if (overIdx === idx) setOverIdx(null)
              }}
              onDrop={(e) => {
                e.preventDefault()
                if (dragIdx !== null && dragIdx !== idx) {
                  onReorderTab?.(dragIdx, idx)
                }
                setDragIdx(null)
                setOverIdx(null)
              }}
              onDragEnd={() => {
                setDragIdx(null)
                setOverIdx(null)
              }}
              onClick={() => onSelectTab(pane.id)}
              onAuxClick={(e) => {
                // Middle-click closes unpinned tabs like a native IDE/browser
                if (e.button === 1 && !pane.pinned) {
                  e.preventDefault()
                  onCloseTab(pane.id)
                }
              }}
              className={`group flex h-7 max-w-[180px] shrink-0 items-center gap-1.5 rounded-md px-2.5 text-[11px] transition-colors cursor-pointer ${
                active
                  ? 'bg-sunken text-fg ring-1 ring-line-strong'
                  : 'text-fg-2 hover:bg-white/[0.04] hover:text-fg'
              } ${overIdx === idx && dragIdx !== idx ? 'ring-1 ring-cobalt' : ''}`}
            >
              {pane.pinned && <Pin className="size-2.5 shrink-0 text-cobalt" />}
              <StatusDot status={pane.attentionState} size={6} />
              <HarnessGlyph harness={harnessesById[pane.harnessId]} size={14} />
              <span className="truncate font-medium">{pane.title}</span>
              <button
                type="button"
                title={pane.pinned ? 'Unpin tab' : 'Pin tab'}
                onClick={(e) => {
                  e.stopPropagation()
                  onTogglePin(pane.id)
                }}
                className="ml-0.5 rounded p-0.5 text-fg-3 opacity-0 hover:bg-white/[0.08] hover:text-fg group-hover:opacity-100 cursor-pointer"
              >
                <Pin className="size-2.5" />
              </button>
              {!pane.pinned && (
                <button
                  type="button"
                  title="Close pane"
                  onClick={(e) => {
                    e.stopPropagation()
                    onCloseTab(pane.id)
                  }}
                  className="rounded p-0.5 text-fg-3 opacity-0 hover:bg-white/[0.08] hover:text-fg group-hover:opacity-100 cursor-pointer"
                >
                  <X className="size-2.5" />
                </button>
              )}
            </div>
          )
        })}
        <button
          type="button"
          title="Launch harness tab"
          onClick={onLaunchTab}
          className="ml-0.5 rounded p-1 text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
        >
          <Plus className="size-3" />
        </button>
        {onOpenDesign && (
          <button
            type="button"
            title="Open Design Mode"
            aria-label="Open Design Mode"
            onClick={onOpenDesign}
            className="ml-0.5 rounded p-1 text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
          >
            <Crosshair className="size-3" />
          </button>
        )}
      </div>

      <div className="flex shrink-0 items-center gap-0.5 pl-1">
        <button
          type="button"
          title="Split right"
          onClick={() => onSplit('vertical')}
          className="rounded p-1 text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
        >
          <Columns2 className="size-3" />
        </button>
        <button
          type="button"
          title="Split down"
          onClick={() => onSplit('horizontal')}
          className="rounded p-1 text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
        >
          <Rows2 className="size-3" />
        </button>
      </div>
          {activePaneId && (
        <div className="flex items-center gap-1">
          {queued.length > 0 && (
            <span
              className="rounded bg-cobalt/15 px-1.5 py-0.5 font-mono text-[9px] text-cobalt"
              title={queued.map((prompt) => prompt.text).join('\n')}
            >
              <button
                type="button"
                onClick={() => {
                  clearPromptQueue(activePaneId)
                  setFailedPaneId(null)
                }}
                className="ml-1 text-fg-3 hover:text-fg"
                title="Clear queue"
              >
                ×
              </button>
              {queued.length} queued{activeState === 'working' ? ' · busy' : ''}
            </span>
          )}
          {queued.length > 0 && (
            <button type="button" disabled={!canSend || sending} onClick={() => void sendNext()}
              className="whitespace-nowrap rounded px-1.5 py-0.5 text-[10px] text-cobalt hover:bg-white/[0.06] disabled:opacity-50">
              Send next
            </button>
          )}
          {failedPaneId === activePaneId && <span role="alert" className="text-[10px] text-fail">Could not send prompt.</span>}
          <button
            type="button"
            title="Queue a prompt to send later"
            onClick={() => setComposerOpen(!composerOpen)}
            className="rounded px-1.5 py-0.5 text-[10px] text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
          >
            + Queue
          </button>
          {composerOpen && (
            <input
              key={activePaneId}
              ref={composerRef}
              value={draft ?? ''}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  enqueuePrompt(activePaneId, draft ?? '')
                  setDraft(undefined)
                  setComposerOpen(false)
                } else if (e.key === 'Escape') {
                  setDraft(undefined)
                  setComposerOpen(false)
                }
                e.stopPropagation()
              }}
              placeholder="prompt…"
              className="w-40 rounded border border-line bg-surface px-1.5 py-0.5 text-[10px] text-fg"
            />
          )}
        </div>
      )}
</div>
  )
}
