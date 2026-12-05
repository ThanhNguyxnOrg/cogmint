import { render, screen, waitFor } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

vi.mock('../../lib/tauri', () => ({
  listLooseEnds: vi.fn(async () => [
    {
      id: 1,
      harnessId: 'claude',
      sessionId: 'sess-1',
      worktreePath: '/wt/a',
      text: 'write the retry test',
      status: 'open',
      createdAt: 0,
      resolvedAt: null,
    },
  ]),
  resolveLooseEnd: vi.fn(async () => {}),
  isTauriRuntime: () => false,
}))

test('LooseEnds lists open items and blocks-removal notice', async () => {
  const { LooseEnds } = await import('./LooseEnds')
  render(<LooseEnds />)
  await waitFor(() => expect(screen.getByText('write the retry test')).toBeTruthy())
  expect(screen.getByText(/deleting its worktree is refused/)).toBeTruthy()
})
