import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { Slack } from './Slack'

test('the bot token field and the test reply button close the round trip', async () => {
  // The reply needs the bot token; the endpoint never did.
  vi.spyOn(tauri, 'getSlackSettings').mockResolvedValue({
    signingSecret: '8f742231b10e8888abcd99yyyzzz85a5',
    botToken: 'xoxb-saved',
    botUserId: 'U012ABCDEF',
    allowedChannels: ['C012ABCDEF'],
    command: 'cogmint',
    mentions: true,
    channelMessages: false,
    slashCommands: true,
    enabled: true,
  })
  const reply = vi.spyOn(tauri, 'sendTestReply').mockResolvedValue(undefined)
  const save = vi.spyOn(tauri, 'saveSlackSettings').mockResolvedValue(undefined)
  try {
    render(<Slack />)
    // the saved token is shown, and the panel can be typed into unsaved
    const token = await screen.findByPlaceholderText('xoxb-…')
    expect((token as HTMLInputElement).value).toBe('xoxb-saved')
    expect(token).toHaveAttribute('type', 'password')

    fireEvent.change(token, { target: { value: 'xoxb-updated' } })
    fireEvent.click(screen.getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      botToken: 'xoxb-updated',
      allowedChannels: ['C012ABCDEF'],
    })))

    fireEvent.click(screen.getByRole('button', { name: 'Send a test reply' }))
    await waitFor(() => expect(reply).toHaveBeenCalledWith('slack'))
    expect(await screen.findByText(/Test reply posted/)).toBeInTheDocument()
  } finally {
    vi.restoreAllMocks()
  }
})

test('a failed test reply is reported, not swallowed', async () => {
  vi.spyOn(tauri, 'sendTestReply').mockImplementation(async () => {
    throw new Error('no stored slack delivery to reply to')
  })
  try {
    render(<Slack />)
    fireEvent.click(screen.getByRole('button', { name: 'Send a test reply' }))
    expect(
      await screen.findByText('Error: no stored slack delivery to reply to'),
    ).toBeInTheDocument()
  } finally {
    vi.restoreAllMocks()
  }
})