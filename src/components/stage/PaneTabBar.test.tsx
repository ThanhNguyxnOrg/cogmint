import { fireEvent, render, screen } from '@testing-library/react'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { PaneTabBar } from './PaneTabBar'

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
