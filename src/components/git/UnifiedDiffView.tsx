import { useState } from 'react'
import { ExternalLink, MessageSquarePlus } from 'lucide-react'
import type { FileDiffResult } from '../../types/ipc'
import { mapDiffLines, steerPrompt } from '../../lib/diffLines'
import { Btn } from '../ui/Primitives'

interface UnifiedDiffViewProps {
  diff: FileDiffResult | null
  loading: boolean
  staged?: boolean
  onOpenExternal: () => void
  /** Send "path:line — comment" to the pane that owns this worktree. */
  onSteer?: (prompt: string) => void | Promise<void>
}

export function UnifiedDiffView({
  diff,
  loading,
  staged = false,
  onOpenExternal,
  onSteer,
}: UnifiedDiffViewProps) {
  const [selected, setSelected] = useState<number | null>(null)
  const [comment, setComment] = useState('')
  const [sending, setSending] = useState(false)
  const [sendError, setSendError] = useState(false)
  if (loading) {
    return (
      <div className="flex h-full items-center justify-center bg-sunken text-[11px] text-fg-3">
        Loading diff...
      </div>
    )
  }

  if (!diff) {
    return (
      <div className="flex h-full items-center justify-center bg-sunken p-4 text-center text-[11px] text-fg-3">
        Select a modified file above to inspect its read-only unified diff.
      </div>
    )
  }

  const rows = mapDiffLines(diff.unifiedDiff)
  const selectedLine = selected === null ? null : rows[selected]?.newLine
  const send = async () => {
    if (!onSteer || selectedLine == null || sending) return
    setSending(true)
    setSendError(false)
    try {
      await onSteer(`${steerPrompt(diff.path, selectedLine, comment, staged)}\n`)
      setComment('')
      setSelected(null)
    } catch {
      setSendError(true)
    } finally {
      setSending(false)
    }
  }

  return (
    <div className="flex h-full min-h-0 flex-col bg-sunken">
      <div className="flex h-8 shrink-0 items-center justify-between border-y border-line bg-rail px-2.5">
        <div className="flex min-w-0 items-center gap-2">
          <span className="truncate font-mono text-[10px] text-fg-2">{diff.path}</span>
          <span className="rounded bg-white/[0.04] px-1.5 py-0.5 text-[9px] text-fg-3">
            Read-only
          </span>
        </div>
        <Btn variant="ghost" className="h-6 px-1.5 text-[10px]" onClick={onOpenExternal}>
          <ExternalLink className="size-3" />
          Open
        </Btn>
      </div>

      {diff.isBinary ? (
        <div className="p-4 text-center text-[11px] text-fg-3">
          Binary file diff cannot be displayed. Use Open to inspect externally.
        </div>
      ) : (
        <div className="min-h-0 flex-1 overflow-auto p-2 font-mono text-[11px] leading-relaxed selectable">
          {diff.truncated && (
            <div className="mb-2 rounded border border-attn/30 bg-attn/10 px-2 py-1 text-[10px] text-attn">
              Diff truncated at 256 KB. Open in external editor to view full file.
            </div>
          )}
          {rows.map((row, idx) => {
            let cls = 'text-fg-2'
            if (row.text.startsWith('+') && !row.text.startsWith('+++')) {
              cls = 'bg-done/10 text-done'
            } else if (row.text.startsWith('-') && !row.text.startsWith('---')) {
              cls = 'bg-fail/10 text-fail'
            } else if (row.text.startsWith('@@')) {
              cls = 'bg-cobalt/10 text-cobalt'
            }
            const selectable = onSteer && !sending && row.newLine !== null
            const isSelected = selected === idx
            return (
              <div
                key={idx}
                onClick={selectable ? () => setSelected(isSelected ? null : idx) : undefined}
                title={selectable ? `Line ${row.newLine} — click to steer the agent here` : undefined}
                className={`whitespace-pre px-1.5 ${cls} ${
                  selectable ? 'cursor-pointer hover:bg-white/[0.06]' : ''
                } ${isSelected ? 'ring-1 ring-inset ring-cobalt' : ''}`}
              >
                {row.text || ' '}
              </div>
            )
          })}
          {selectedLine != null && (
            <div className="sticky bottom-0 border-t border-line bg-raised px-2.5 py-2">
              <div className="mb-1 font-mono text-[10px] text-fg-2">
                Steer the agent at {diff.path}:{selectedLine}{staged && ' (staged diff)'}
              </div>
              <div className="flex items-center gap-1.5">
                <input
                  autoFocus
                  value={comment}
                  disabled={sending}
                  onChange={(e) => setComment(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      void send()
                    } else if (e.key === 'Escape') {
                      setSelected(null)
                      setComment('')
                      setSendError(false)
                    }
                    e.stopPropagation()
                  }}
                  placeholder="what should the agent change here?"
                  className="flex-1 rounded border border-line bg-surface px-2 py-1 text-[11px] text-fg"
                />
                <Btn
                  variant="primary"
                  className="h-6 px-1.5 text-[10px]"
                  disabled={sending || !onSteer}
                  onClick={() => void send()}
                >
                  <MessageSquarePlus className="size-3" />
                  Send
                </Btn>
              </div>
              {sendError && <p role="alert">Could not send to the focused agent.</p>}
            </div>
          )}
        </div>
      )}
    </div>
  )
}
