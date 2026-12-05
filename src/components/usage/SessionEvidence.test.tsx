import { render, screen, waitFor } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

vi.mock('../../lib/tauri', () => ({
  listSessionEvents: vi.fn(async () => [
    {
      harnessId: 'claude',
      sessionId: 'sess-abcdef123',
      eventKey: 'toolu_01',
      kind: 'tool',
      name: 'Edit',
      detail: '/repo/src/main.rs',
      timestampMs: 0,
    },
  ]),
  isTauriRuntime: () => false,
}))

test('SessionEvidence renders events loaded from local logs', async () => {
  const { SessionEvidence } = await import('./SessionEvidence')
  render(<SessionEvidence />)
  await waitFor(() => expect(screen.getByText('/repo/src/main.rs')).toBeTruthy())
  expect(screen.getByText('Edit')).toBeTruthy()
})