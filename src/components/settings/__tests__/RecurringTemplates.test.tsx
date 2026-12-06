import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import * as tauri from '../../../lib/tauri'
import { useWorkspaceStore } from '../../../stores/useWorkspaceStore'
import { Discord } from '../Discord'
import { Slack } from '../Slack'
import { Telegram } from '../Telegram'

const workspaces = useWorkspaceStore.getState().workspaces

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  useWorkspaceStore.setState({ workspaces })
})

it.each([
  ['discord', Discord, 'Channel', '123'],
  ['slack', Slack, 'Channel', 'C123'],
  ['telegram', Telegram, 'Chat', '-123'],
] as const)('offers and saves read-only templates in the %s settings', async (connector, Panel, field, destination) => {
  const discord = await tauri.getDiscordSettings()
  const slack = await tauri.getSlackSettings()
  const telegram = await tauri.getTelegramSettings()
  vi.spyOn(tauri, 'getDiscordSettings').mockResolvedValue({
    ...discord, enabled: true, publicKey: 'ab'.repeat(32), allowedChannels: ['123'],
  })
  vi.spyOn(tauri, 'getSlackSettings').mockResolvedValue({
    ...slack, enabled: true, signingSecret: 'fixture', botUserId: 'U_BOT', allowedChannels: ['C123'],
  })
  vi.spyOn(tauri, 'getTelegramSettings').mockResolvedValue({
    ...telegram, enabled: true, botToken: 'fixture', secretToken: 'a'.repeat(32), allowedChats: [-123],
  })
  const list = vi.spyOn(tauri, 'listRecurringTemplates').mockResolvedValue([{
    id: 'ci-failures', name: 'CI failures', description: 'Explains failed checks.',
    skill: 'ci-failure-triage', triggers: ['Explicit template request'],
    defaultCadence: 'daily', defaultMinuteOfDay: 540, settings: null,
  }])
  const save = vi.spyOn(tauri, 'saveRecurringTemplate').mockResolvedValue()
  useWorkspaceStore.setState({ workspaces: [{
    id: 'workspace', projectId: 'project', name: 'Workspace', path: '/repo',
    branch: null, isGitRepo: true, isWorktree: false, shellProfile: null, trusted: false,
  }] })

  render(<Panel />)
  expect(await screen.findByText('template ci-failures')).toBeInTheDocument()
  expect(list).toHaveBeenCalledExactlyOnceWith(connector)
  expect(screen.queryByText(/GitHub events:/)).not.toBeInTheDocument()
  const enable = screen.getByRole('button', { name: 'Enable template' })
  expect(enable).toBeDisabled()
  fireEvent.change(screen.getByRole('combobox', { name: field }), { target: { value: destination } })
  fireEvent.change(screen.getByRole('combobox', { name: 'Local Git workspace' }), { target: { value: 'workspace' } })
  fireEvent.click(enable)
  await waitFor(() => expect(save).toHaveBeenCalledExactlyOnceWith({
    templateId: 'ci-failures', connector, repo: destination, workspaceId: 'workspace',
    cadence: 'daily', minuteOfDay: 540, enabled: true,
  }))
  expect(await screen.findByText('Template saved.')).toBeInTheDocument()
})
