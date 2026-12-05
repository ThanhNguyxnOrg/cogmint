import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

vi.mock('../../lib/tauri', () => ({
  writePty: vi.fn(async () => {}),
}))

const diff = {
  path: 'src/main.rs',
  isBinary: false,
  truncated: false,
  unifiedDiff: [
    'diff --git a/src/main.rs b/src/main.rs',
    '--- a/src/main.rs',
    '+++ b/src/main.rs',
    '@@ -1,2 +1,3 @@',
    ' fn main() {',
    '+    new_call();',
    ' }',
  ].join('\n'),
}

test('clicking an added line opens the steer composer and sends path:line', async () => {
  const onSteer = vi.fn()
  const { UnifiedDiffView } = await import('./UnifiedDiffView')
  render(<UnifiedDiffView diff={diff as never} loading={false} onOpenExternal={() => {}} onSteer={onSteer} />)

  // The '+ new_call();' row is new-file line 2
  fireEvent.click(screen.getByTitle('Line 2 — click to steer the agent here'))
  await waitFor(() => expect(screen.getByPlaceholderText(/what should the agent change/i)).toBeTruthy())
  expect(screen.getByText(/Steer the agent at src\/main\.rs:2/)).toBeTruthy()

  fireEvent.change(screen.getByPlaceholderText(/what should the agent change/i), {
    target: { value: 'use a Vec here' },
  })
  fireEvent.click(screen.getByText('Send'))
  expect(onSteer).toHaveBeenCalledWith('src/main.rs:2 — use a Vec here\r')
})

test('labels staged coordinates and preserves a failed draft', async () => {
  const { UnifiedDiffView } = await import('./UnifiedDiffView')
  const onSteer = vi.fn().mockRejectedValue(new Error('PTY unavailable'))
  render(<UnifiedDiffView diff={diff} loading={false} staged onOpenExternal={() => {}} onSteer={onSteer} />)
  fireEvent.click(screen.getByTitle('Line 2 — click to steer the agent here'))
  const editor = screen.getByRole('textbox')
  fireEvent.change(editor, { target: { value: 'keep me' } })
  fireEvent.click(screen.getByRole('button', { name: 'Send' }))
  expect(await screen.findByRole('alert')).toBeInTheDocument()
  expect(editor).toHaveValue('keep me')
  expect(onSteer).toHaveBeenCalledWith('src/main.rs:2 (staged diff) — keep me\r')
})
