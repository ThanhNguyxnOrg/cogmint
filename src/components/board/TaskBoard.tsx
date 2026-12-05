import { AlertTriangle, CheckCircle2, Clock, Loader2 } from 'lucide-react'
import type { LaneId, TaskCard } from '../../stores/useTaskBoard'
import { useTaskBoard } from '../../stores/useTaskBoard'

const LANES: Array<{ id: LaneId; label: string; icon: typeof Clock; accent: string }> = [
  { id: 'needs_you', label: 'Needs you', icon: AlertTriangle, accent: 'text-attn' },
  { id: 'working', label: 'Working', icon: Loader2, accent: 'text-cobalt' },
  { id: 'waiting', label: 'Idle', icon: Clock, accent: 'text-fg-3' },
  { id: 'done', label: 'Done', icon: CheckCircle2, accent: 'text-done' },
]

function Card({ card, onOpen }: { card: TaskCard; onOpen: () => void }) {
  return (
    <button
      type="button"
      onClick={onOpen}
      className="w-full rounded-lg border border-line bg-raised p-3 text-left transition-[border-color,transform] hover:-translate-y-0.5 hover:border-line-strong cursor-pointer"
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
export function TaskBoard({ onOpenPane }: { onOpenPane: (paneId: string) => void }) {
  const board = useTaskBoard()

  return (
    <section aria-label="Task Board" className="flex h-full min-h-0 min-w-0 flex-1 flex-col overflow-y-auto bg-canvas p-5 lg:p-8">
      <div className="mx-auto w-full max-w-6xl space-y-7">
        <div>
          <p className="mb-2 text-[10px] font-medium tracking-[0.16em] text-mint uppercase">Agent overview</p>
          <h1 className="text-2xl font-semibold tracking-tight text-fg">Task Board</h1>
          <p className="mt-2 text-xs leading-5 text-fg-3">
            {board.total} live agent session(s), grouped by what needs you. Select a session to open its terminal.
          </p>
        </div>

        <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-4">
          {LANES.map((lane) => {
            const Icon = lane.icon
            const cards = board[lane.id]
            return (
              <div key={lane.id} className="min-w-0 space-y-3 rounded-xl border border-line bg-rail/60 p-3">
                <div className="flex items-center gap-2 px-1 py-2">
                  <Icon className={`size-3.5 ${lane.accent}`} />
                  <span className="text-[11px] font-semibold text-fg">{lane.label}</span>
                  <span className="ml-auto font-mono text-[10px] text-fg-3">{cards.length}</span>
                </div>
                <div className="space-y-1.5">
                  {cards.length === 0 && (
                    <div className="rounded-lg border border-dashed border-line px-3 py-10 text-center text-[11px] text-fg-3">
                      No sessions
                    </div>
                  )}
                  {cards.map((card) => (
                    <Card
                      key={card.paneId}
                      card={card}
                      onOpen={() => onOpenPane(card.paneId)}
                    />
                  ))}
                </div>
              </div>
            )
          })}
        </div>
      </div>
    </section>
  )
}