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
    if (source === 'discord') await screen.findByLabelText('Public key')
    fireEvent.click(screen.getByRole('button', { name: 'Send a test reply' }))
    expect(send).toHaveBeenCalledExactlyOnceWith(source)
    expect(await screen.findByText(/Test reply sent/)).toBeInTheDocument()
  })

  it.each([
    [Slack, /Reply bot token/],
    [Telegram, /^Bot token$/],
    [GitHub, /Reply token/],
    [Discord, /^Public key$/],
  ] as const)('clears the last test reply on a credential edit or save (%#)', async (Panel, credential) => {
    vi.spyOn(tauri, 'sendTestReply').mockResolvedValue(undefined)
    vi.spyOn(tauri, 'saveSlackSettings').mockResolvedValue(undefined)
    vi.spyOn(tauri, 'saveTelegramSettings').mockResolvedValue(undefined)
    vi.spyOn(tauri, 'saveGitHubSettings').mockResolvedValue(undefined)
    vi.spyOn(tauri, 'saveDiscordSettings').mockImplementation(async (settings) => settings)
    render(<Panel />)
    const input = await screen.findByLabelText(credential)

    const send = async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Send a test reply' }))
      expect(await screen.findByText(/Test reply sent/)).toBeInTheDocument()
    }

    await send()
    fireEvent.change(input, { target: { value: Panel === Discord ? 'ab'.repeat(32) : 'new-credential' } })
    expect(screen.queryByText(/Test reply sent/)).not.toBeInTheDocument()

    await send()
    fireEvent.click(screen.getByRole('button', { name: 'Save' }))
    expect(screen.queryByText(/Test reply sent/)).not.toBeInTheDocument()
    expect(await screen.findByText(/^Saved\./)).toBeInTheDocument()
  })

  it('sends the result when marking a connector job integrated', async () => {
    const jobs = vi.spyOn(tauri, 'listJobs').mockResolvedValueOnce([{
      id: 'job',
      intent: { source: 'webhook:slack', replyTo: 'slack', text: 'review this', repoPath: '/repo' },
      plan: { tasks: [], mayPush: false },
      status: 'review',
      canReply: true,
      replyStatus: null,
      replySummary: null,
      createdAt: 0,
      updatedAt: 0,
    }]).mockResolvedValue([])
    const checkWarning = 'Job status saved. GitHub check not reported: test warning'
    const setStatus = vi.spyOn(tauri, 'setJobStatus').mockResolvedValue({ replySent: true, checkWarning })
    render(<Jobs />)
    const integrate = await screen.findByRole('button', { name: 'Mark integrated and send reply' })
    expect(integrate).toBeDisabled()
    fireEvent.change(screen.getByLabelText('Job result to send'), { target: { value: 'Review done' } })
    fireEvent.click(integrate)
    expect(setStatus).toHaveBeenCalledExactlyOnceWith('job', 'integrated', 'Review done')
    expect(await screen.findByText(/Job integrated and reply sent/)).toBeInTheDocument()
    expect(screen.getByRole('alert')).toHaveTextContent(checkWarning)
    expect(jobs).toHaveBeenCalledTimes(2)
  })

  it('integrates Linear and generic jobs without offering to send a reply', async () => {
    vi.spyOn(tauri, 'listJobs').mockResolvedValueOnce([
      { source: 'linear', replyTo: 'https://linear.app/team/issue/TEST-1' },
      { source: 'webhook:slack', replyTo: null },
    ].map((intent) => ({
      id: intent.source,
      intent: { ...intent, text: 'review this', repoPath: '/repo' },
      plan: { tasks: [], mayPush: false },
      status: 'review',
      canReply: false,
      replyStatus: null,
      replySummary: null,
      createdAt: 0,
      updatedAt: 0,
    }))).mockResolvedValue([])
    const setStatus = vi.spyOn(tauri, 'setJobStatus').mockResolvedValue({ replySent: false, checkWarning: null })
    render(<Jobs />)
    const integrate = await screen.findAllByRole('button', { name: 'Mark integrated' })
    expect(integrate).toHaveLength(2)
    expect(screen.queryByLabelText('Job result to send')).not.toBeInTheDocument()
    expect(integrate[0]).toBeEnabled()
    expect(integrate[1]).toBeEnabled()
    fireEvent.click(integrate[0])
    expect(setStatus).toHaveBeenCalledExactlyOnceWith('linear', 'integrated', undefined)
  })

  it('shows when an integrated job could not reply because its window expired', async () => {
    vi.spyOn(tauri, 'listJobs').mockResolvedValue([{
      id: 'job',
      intent: { source: 'webhook:slack', replyTo: 'slack', text: 'review this', repoPath: '/repo' },
      plan: { tasks: [], mayPush: false },
      status: 'integrated',
      replyStatus: 'expired',
      canReply: true,
      replySummary: 'A result to deliver manually',
      createdAt: 0,
      updatedAt: 0,
    }])
    render(<Jobs />)
    expect(await screen.findByText(/Reply not sent because the reply window expired/)).toBeInTheDocument()
    expect(screen.getByLabelText('Job result')).toHaveValue('A result to deliver manually')
    expect(screen.getByLabelText('Job result')).toHaveAttribute('readonly')
  })

  it('offers a resend only for a rejected reply', async () => {
    vi.spyOn(tauri, 'listJobs').mockResolvedValue(
      (['rejected', 'unconfirmed', 'sent', 'expired'] as const).map((replyStatus) => ({
        id: replyStatus,
        intent: { source: 'webhook:slack', replyTo: 'slack', text: 'review this', repoPath: '/repo' },
        plan: { tasks: [], mayPush: false },
        status: 'integrated',
        replyStatus,
        canReply: true,
        replySummary: 'A saved result',
        createdAt: 0,
        updatedAt: 0,
      })),
    )
    const resend = vi.spyOn(tauri, 'resendJobReply').mockResolvedValue(true)
    render(<Jobs />)
    expect(await screen.findByText(/Reply delivery is unconfirmed/)).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Resend reply' }))
    expect(resend).toHaveBeenCalledExactlyOnceWith('rejected')
    expect(await screen.findByText(/Reply sent to the original conversation/)).toBeInTheDocument()
  })
})
