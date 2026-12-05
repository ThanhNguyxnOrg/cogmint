import { AlertTriangle, CheckCircle2, Clock, Loader2 } from 'lucide-react'
import type { LaneId, TaskCard } from '../../stores/useTaskBoard'
import { useTaskBoard } from '../../stores/useTaskBoard'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'

const LANES: Array<{ id: LaneId; label: string; icon: typeof Clock; accent: string }> = [
  { id: 'needs_you', label: 'Needs you', icon: AlertTriangle, accent: 'text-warn' },
  { id: 'working', label: 'Working', icon: Loader2, accent: 'text-cobalt' },
  { id: 'waiting', label: 'Idle', icon: Clock, accent: 'text-fg-3' },
  { id: 'done', label: 'Done', icon: CheckCircle2, accent: 'text-done' },
]

function Card({ card, onOpen }: { card: TaskCard; onOpen: () => void }) {
  return (
    <button
      type="button"
      onClick={onOpen}
      className="w-full rounded-md border border-line bg-raised px-2.5 py-2 text-left hover:border-line-strong cursor-pointer"
    >
      <div className="truncate text-[11px] font-medium text-fg">{card.title}</div>
      <div className="mt-0.5 flex items-center gap-1.5 text-[9px] text-fg-3">
        <span className="font-mono">{card.harnessName}</span>
        <span>·</span>
        <span className="truncate">{card.workspaceName}</span>
        {card.branch && (
          <>
            <span>·</span>
            <span className="truncate font-mono">{card.branch}</span>
          </>
        )}
      </div>
      {card.latestWords && (
        <div className="mt-1 line-clamp-2 text-[10px] text-fg-2">{card.latestWords}</div>
      )}
      {card.queued > 0 && (
        <div className="mt-1 font-mono text-[9px] text-cobalt">{card.queued} queued</div>
      )}
    </button>
  )
}

/**
 * Task board: lanes over the *live* panes (Needs you / Working / Idle / Done).
 * Derived state — no duplicate task database to drift out of sync.
 */
export function TaskBoard() {
  const board = useTaskBoard()
  const focusPane = useWorkspaceStore((s) => s.focusPane)
  const setActiveWorkspace = useWorkspaceStore((s) => s.setActiveWorkspace)
  const panesById = useWorkspaceStore((s) => s.panesById)

  return (
    <div className="flex h-full min-h-0 flex-1 flex-col overflow-y-auto bg-canvas p-6">
      <div className="mx-auto w-full max-w-6xl space-y-4">
        <div>
          <h1 className="text-[15px] font-semibold text-fg">Task Board</h1>
          <p className="text-[10px] text-fg-3">
            {board.total} live agent session(s), grouped by what needs you. Click a card to jump to it.
          </p>
        </div>

        <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-4">
          {LANES.map((lane) => {
            const Icon = lane.icon
            const cards = board[lane.id]
            return (
              <div key={lane.id} className="space-y-2">
                <div className="flex items-center gap-1.5 border-b border-line pb-1.5">
                  <Icon className={`size-3.5 ${lane.accent}`} />
                  <span className="text-[11px] font-semibold text-fg">{lane.label}</span>
                  <span className="ml-auto font-mono text-[10px] text-fg-3">{cards.length}</span>
                </div>
                <div className="space-y-1.5">
                  {cards.length === 0 && (
                    <div className="rounded-md border border-dashed border-line px-2.5 py-4 text-center text-[10px] text-fg-3">
                      empty
                    </div>
                  )}
                  {cards.map((card) => (
                    <Card
                      key={card.paneId}
                      card={card}
                      onOpen={() => {
                        const pane = panesById[card.paneId]
                        if (pane) setActiveWorkspace(pane.workspaceId)
                        focusPane(card.paneId)
                      }}
                    />
                  ))}
                </div>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}