import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { Webhooks } from './Webhooks'

test('planning a verified delivery requires a workspace and defaults to read only', async () => {
  const oldWorkspaces = useWorkspaceStore.getState().workspaces
  useWorkspaceStore.setState({ workspaces: [{
    id: 'w', projectId: 'p', name: 'Repo', path: '/repo',
    branch: null, isGitRepo: true, isWorktree: false, trusted: true, shellProfile: null,
  }] })
  vi.spyOn(tauri, 'listWebhookDeliveries').mockResolvedValue([
    { id: 'same', source: 'source-a', body: 'Review this', timestamp: 1, receivedAt: 2 },
    { id: 'same', source: 'source-b', body: 'Review that', timestamp: 1, receivedAt: 2 },
  ])
  const plan = vi.spyOn(tauri, 'planJobFromDelivery').mockImplementation(async () => {
    throw new Error('Test error')
  })
  try {
    render(<Webhooks />)
    expect(screen.getByText(/Configured Slack, Telegram, and GitHub connectors start headless jobs for verified requests from allowlisted actors/)).toBeInTheDocument()
    const buttons = await screen.findAllByRole('button', { name: 'Plan' })
    expect(buttons[1]).toBeDisabled()
    fireEvent.change(screen.getByRole('combobox', { name: 'Workspace' }), { target: { value: 'w' } })
    const capability = screen.getByRole('combobox', { name: 'Capability' })
    expect(capability).toHaveValue('read')
    fireEvent.change(capability, { target: { value: 'worktree' } })
    const writers = screen.getByRole('spinbutton', { name: 'Writers' })
    fireEvent.change(writers, { target: { value: '-1' } })
    expect(buttons[1]).toBeDisabled()
    fireEvent.change(writers, { target: { value: '1.5' } })
    expect(buttons[1]).toBeDisabled()
    fireEvent.change(capability, { target: { value: 'read' } })
    fireEvent.click(buttons[1])
    await waitFor(() => expect(plan).toHaveBeenCalledWith('source-b', 'same', 'w', 'read', 0))
    expect(await screen.findByText('Test error')).toBeInTheDocument()
  } finally {
    vi.restoreAllMocks()
    useWorkspaceStore.setState({ workspaces: oldWorkspaces })
  }
})
