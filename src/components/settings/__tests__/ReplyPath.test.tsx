import { fireEvent, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import * as tauri from '../../../lib/tauri'
import { Discord } from '../Discord'
import { GitHub } from '../GitHub'
import { Jobs } from '../Jobs'
import { Slack } from '../Slack'
import { Telegram } from '../Telegram'

afterEach(() => vi.restoreAllMocks())

describe('connector replies', () => {
  it.each([
    ['slack', Slack],
    ['telegram', Telegram],
    ['github', GitHub],
    ['discord', Discord],
  ] as const)('sends a test reply from the %s panel', async (source, Panel) => {
    const send = vi.spyOn(tauri, 'sendTestReply').mockResolvedValue(undefined)
    render(<Panel />)
    if (source === 'discord') await screen.findByLabelText('Application public key')
    fireEvent.click(screen.getByRole('button', { name: 'Send a test reply' }))
    expect(send).toHaveBeenCalledExactlyOnceWith(source)
    expect(await screen.findByText(/Test reply sent/)).toBeInTheDocument()
  })

  it('sends the result when marking a connector job integrated', async () => {
    const jobs = vi.spyOn(tauri, 'listJobs').mockResolvedValueOnce([{
      id: 'job',
      intent: { source: 'webhook:slack', replyTo: 'slack', text: 'review this', repoPath: '/repo' },
      plan: { tasks: [], mayPush: false },
      status: 'review',
      createdAt: 0,
      updatedAt: 0,
    }]).mockResolvedValue([])
    const setStatus = vi.spyOn(tauri, 'setJobStatus').mockResolvedValue(true)
    render(<Jobs />)
    const integrate = await screen.findByRole('button', { name: 'Mark integrated and send reply' })
    expect(integrate).toBeDisabled()
    fireEvent.change(screen.getByLabelText('Job result to send'), { target: { value: 'Review done' } })
    fireEvent.click(integrate)
    expect(setStatus).toHaveBeenCalledExactlyOnceWith('job', 'integrated', 'Review done')
    expect(await screen.findByText(/Job integrated and reply sent/)).toBeInTheDocument()
    expect(jobs).toHaveBeenCalledTimes(2)
  })
})
