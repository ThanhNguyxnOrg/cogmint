import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { vi } from 'vitest'
import { writePty } from '../../lib/tauri'
import type { PaneRuntimeState } from '../../types/workspace'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { PaneTabBar } from './PaneTabBar'

vi.mock('../../lib/tauri', () => ({ writePty: vi.fn() }))

test('switching tabs keeps the queue draft with its original pane', () => {
  const props = {
    panes: [],
    harnessesById: {},
    isFocused: true,
    onSelectTab: () => {},
    onCloseTab: () => {},
    onTogglePin: () => {},
    onLaunchTab: () => {},
    onSplit: () => {},
  }
  const { rerender } = render(<PaneTabBar {...props} activePaneId="original" />)
  fireEvent.click(screen.getByRole('button', { name: '+ Queue' }))
  fireEvent.change(screen.getByRole('textbox'), { target: { value: 'first draft' } })
  fireEvent.click(screen.getByRole('button', { name: '+ Queue' }))
  expect(screen.queryByRole('textbox')).not.toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: '+ Queue' }))
  expect(screen.getByRole('textbox')).toHaveValue('first draft')

  rerender(<PaneTabBar {...props} activePaneId="other" />)
  expect(screen.queryByRole('textbox')).not.toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: '+ Queue' }))
  expect(screen.getByRole('textbox')).toHaveValue('')

  rerender(<PaneTabBar {...props} activePaneId="original" />)
  expect(screen.getByRole('textbox')).toHaveValue('first draft')
  fireEvent.keyDown(screen.getByRole('textbox'), { key: 'Enter' })
  const { queuedPrompts, clearPromptQueue } = useWorkspaceStore.getState()
  expect(queuedPrompts.original).toEqual([expect.objectContaining({ text: 'first draft' })])
  expect(queuedPrompts.other).toBeUndefined()
  clearPromptQueue('original')
})

test('Send next retains a failed prompt and removes only the head on success', async () => {
  const { enqueuePrompt, clearPromptQueue } = useWorkspaceStore.getState()
  enqueuePrompt('agent', 'first')
  enqueuePrompt('agent', 'second')
  vi.mocked(writePty).mockRejectedValueOnce(new Error('not connected')).mockResolvedValueOnce(undefined)
  render(<PaneTabBar panes={[{ id: 'agent', attentionState: 'idle' } as PaneRuntimeState]}
    activePaneId="agent" harnessesById={{}} isFocused onSelectTab={() => {}} onCloseTab={() => {}}
    onTogglePin={() => {}} onLaunchTab={() => {}} onSplit={() => {}} />)
  const send = screen.getByRole('button', { name: 'Send next' })
  expect(writePty).not.toHaveBeenCalled()
  fireEvent.click(send)
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not send prompt.')
  expect(useWorkspaceStore.getState().queuedPrompts.agent.map((p) => p.text)).toEqual(['first', 'second'])
  fireEvent.click(send)
  await waitFor(() => expect(useWorkspaceStore.getState().queuedPrompts.agent.map((p) => p.text)).toEqual(['second']))
  expect(vi.mocked(writePty).mock.calls).toEqual([['agent', 'first\r'], ['agent', 'first\r']])
  clearPromptQueue('agent')
})
