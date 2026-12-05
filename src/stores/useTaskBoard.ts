import { useWorkspaceStore } from './useWorkspaceStore'
import type { HarnessSpec } from '../types/ipc'
import type { PaneRuntimeState, WorkspaceRecord } from '../types/workspace'

export type LaneId = 'needs_you' | 'working' | 'waiting' | 'done'

export interface TaskCard {
  paneId: string
  title: string
  harnessName: string
  workspaceName: string
  branch: string | null
  latestWords: string | null
  queued: number
  lane: LaneId
}

export interface TaskBoard {
  needs_you: TaskCard[]
  working: TaskCard[]
  waiting: TaskCard[]
  done: TaskCard[]
  total: number
}

/** Lanes are derived from live pane state — the board is never a second source of truth. */
export function deriveTaskBoard(
  panesById: Record<string, PaneRuntimeState>,
  workspaces: WorkspaceRecord[],
  harnesses: HarnessSpec[],
  queuedPrompts: Record<string, readonly unknown[]>,
): TaskBoard {
  const wsName = (id: string) =>
    workspaces.find((w) => w.id === id)?.name ?? 'unknown workspace'
  const wsBranch = (id: string) => workspaces.find((w) => w.id === id)?.branch ?? null
  const hName = (id: string) => harnesses.find((h) => h.id === id)?.name ?? id

  const laneOf = (state: string): LaneId => {
    if (state === 'needs_attention' || state === 'failed') return 'needs_you'
    if (state === 'working') return 'working'
    if (state === 'done' || state === 'hibernated') return 'done'
    return 'waiting'
  }

  const board: TaskBoard = { needs_you: [], working: [], waiting: [], done: [], total: 0 }
  for (const pane of Object.values(panesById)) {
    const card: TaskCard = {
      paneId: pane.id,
      title: pane.title,
      harnessName: hName(pane.harnessId),
      workspaceName: wsName(pane.workspaceId),
      branch: wsBranch(pane.workspaceId),
      latestWords: pane.latestWords ?? null,
      queued: queuedPrompts[pane.id]?.length ?? 0,
      lane: laneOf(pane.attentionState ?? 'idle'),
    }
    board[card.lane].push(card)
    board.total += 1
  }
  return board
}

/** Hook form: subscribe to the three slices the board derives from. */
export function useTaskBoard(): TaskBoard {
  const panesById = useWorkspaceStore((s) => s.panesById)
  const workspaces = useWorkspaceStore((s) => s.workspaces)
  const harnesses = useWorkspaceStore((s) => s.harnesses)
  const queuedPrompts = useWorkspaceStore((s) => s.queuedPrompts)
  return deriveTaskBoard(panesById, workspaces, harnesses, queuedPrompts)
}