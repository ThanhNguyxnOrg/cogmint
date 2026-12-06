import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { GitHub } from './GitHub'

test('offers templates after saving an enabled connector and requires a repository and workspace', async () => {
  const oldWorkspaces = useWorkspaceStore.getState().workspaces
  useWorkspaceStore.setState({ workspaces: [{
    id: 'workspace', projectId: 'project', name: 'Workspace', path: '/repo',
    branch: null, isGitRepo: true, isWorktree: false, shellProfile: null, trusted: false,
  }] })
  let settings = {
    webhookSecret: 'test-signing-key', botLogin: 'cogmint[bot]', allowedRepos: ['octocat/hello-world'],
    appId: '', appPrivateKeyConfigured: false,
    command: '/cogmint', issueAssigned: true, issueCommand: true, pullRequestReview: true, enabled: false,
  }
  vi.spyOn(tauri, 'getGitHubSettings').mockImplementation(async () => settings)
  vi.spyOn(tauri, 'saveGitHubSettings').mockImplementation(async (next) => { settings = next })
  const list = vi.spyOn(tauri, 'listRecurringTemplates').mockRejectedValueOnce(new Error('Unavailable')).mockResolvedValue([{
    id: 'ci-failures',
    name: 'CI failures',
    description: 'Explains failed checks and keeps a list of flaky ones.',
    skill: 'ci-failure-triage',
    triggers: ['Workflow run completed with a failure'],
    defaultCadence: 'weekly',
    defaultMinuteOfDay: 540,
    settings: null,
  }])
  const save = vi.spyOn(tauri, 'saveRecurringTemplate').mockResolvedValue()
  try {
    render(<GitHub />)
    await waitFor(() => expect(screen.getByDisplayValue('octocat/hello-world')).toBeInTheDocument())
    expect(screen.queryByRole('region', { name: 'Recurring templates' })).not.toBeInTheDocument()
    expect(list).not.toHaveBeenCalled()
    fireEvent.click(screen.getByRole('checkbox', { name: /Enable the endpoint/ }))
    expect(screen.queryByRole('region', { name: 'Recurring templates' })).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Save' }))
    expect(await screen.findByText('Could not load recurring templates.')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Retry loading templates' }))
    expect(await screen.findByText('ci-failure-triage')).toBeInTheDocument()
    expect(screen.queryByText('Could not load recurring templates.')).not.toBeInTheDocument()
    expect(screen.getByText(/Workflow run completed with a failure/)).toBeInTheDocument()

    const enable = screen.getByRole('button', { name: 'Enable template' })
    expect(enable).toBeDisabled()
    fireEvent.change(screen.getByRole('combobox', { name: 'Repository' }), { target: { value: 'octocat/hello-world' } })
    expect(enable).toBeDisabled()
    fireEvent.change(screen.getByRole('combobox', { name: 'Local Git workspace' }), { target: { value: 'workspace' } })
    expect(screen.getByRole('combobox', { name: 'Repeat' })).toHaveValue('weekly')
    expect(screen.getByLabelText('Local time')).toHaveValue('09:00')
    fireEvent.change(screen.getByRole('combobox', { name: 'Repeat' }), { target: { value: 'weekdays' } })
    fireEvent.change(screen.getByLabelText('Local time'), { target: { value: '14:30' } })
    await act(async () => { fireEvent.click(enable) })
    await waitFor(() => expect(save).toHaveBeenCalledWith({
      templateId: 'ci-failures', repo: 'octocat/hello-world', workspaceId: 'workspace',
      cadence: 'weekdays', minuteOfDay: 870, enabled: true,
    }))
    fireEvent.change(screen.getByRole('combobox', { name: 'Repository' }), { target: { value: '' } })
    expect(screen.getByText('Choose an available repository and workspace to save changes.')).toBeInTheDocument()
    expect(screen.queryByText(/^Paused:/)).not.toBeInTheDocument()
    fireEvent.change(screen.getByRole('combobox', { name: 'Repository' }), { target: { value: 'octocat/hello-world' } })
    act(() => useWorkspaceStore.setState((state) => ({
      workspaces: state.workspaces.map((workspace) => ({ ...workspace, unavailable: true })),
    })))
    expect(screen.getByText(/^Paused:/)).toBeInTheDocument()
    expect(screen.queryByRole('option', { name: 'Workspace — /repo' })).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeDisabled()
    const disable = await screen.findByRole('button', { name: 'Disable template' })
    await act(async () => { fireEvent.click(disable) })
    await waitFor(() => expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ enabled: false })))
    expect(await screen.findByText('Template disabled.')).toBeInTheDocument()
  } finally {
    cleanup()
    vi.restoreAllMocks()
    useWorkspaceStore.setState({ workspaces: oldWorkspaces })
  }
})
