import { describe, expect, test } from 'vitest'
import { deriveTaskBoard } from './useTaskBoard'
import type { WorkspaceRecord } from '../types/workspace'

const ws = [
  { id: 'w1', projectId: 'p', name: 'repo-a', path: '/a', branch: 'feat/x', isGitRepo: true, isWorktree: true, trusted: true, shellProfile: null },
  { id: 'w2', projectId: 'p', name: 'repo-b', path: '/b', branch: null, isGitRepo: true, isWorktree: false, trusted: true, shellProfile: null },
] satisfies WorkspaceRecord[]
const hs = [{ id: 'claude', name: 'Claude Code' }] as never

function pane(id: string, wsId: string, state: string) {
  return { id, workspaceId: wsId, harnessId: 'claude', title: `pane ${id}`, pinned: false, resumeSessionId: null, lastSummary: null, customArgs: [], attentionState: state, latestWords: null }
}

describe('deriveTaskBoard', () => {
  test('omits panes whose workspace cannot be opened', () => {
    const board = deriveTaskBoard(
      { a: pane('a', 'w1', 'idle'), b: pane('b', 'w2', 'failed'), c: pane('c', 'missing', 'idle') } as never,
      [ws[0], { ...ws[1], unavailable: true }], hs, {},
    )
    expect(board.total).toBe(1)
    expect(board.waiting.map((card) => card.paneId)).toEqual(['a'])
  })
  test('groups live panes into needs_you / working / waiting / done', () => {
    const board = deriveTaskBoard(
      { a: pane('a', 'w1', 'needs_attention'), b: pane('b', 'w1', 'working'), c: pane('c', 'w2', 'idle'), d: pane('d', 'w2', 'done') } as never,
      ws, hs, {},
    )
    expect(board.total).toBe(4)
    expect(board.needs_you.map((c) => c.paneId)).toEqual(['a'])
    expect(board.working.map((c) => c.paneId)).toEqual(['b'])
    expect(board.waiting.map((c) => c.paneId)).toEqual(['c'])
    expect(board.done.map((c) => c.paneId)).toEqual(['d'])
    expect(board.needs_you[0].branch).toBe('feat/x')
    expect(board.needs_you[0].harnessName).toBe('Claude Code')
  })

  test('failed goes to needs_you, queued counts ride along', () => {
    const board = deriveTaskBoard(
      { a: pane('a', 'w1', 'failed') } as never,
      ws, hs, { a: ['do x', 'do y'] },
    )
    expect(board.needs_you).toHaveLength(1)
    expect(board.needs_you[0].queued).toBe(2)
  })
})
