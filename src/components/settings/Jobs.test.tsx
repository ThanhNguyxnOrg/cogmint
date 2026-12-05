import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { Jobs } from './Jobs'

test('an idle Jobs panel discovers new connector jobs and stops polling on unmount', async () => {
  vi.useFakeTimers()
  const job: Awaited<ReturnType<typeof tauri.listJobs>>[number] = {
    id: 'job',
    intent: { source: 'webhook:github', text: 'Incoming connector job', repoPath: '/repo', replyTo: null },
    plan: { mayPush: false, tasks: [] },
    status: 'integrated',
    canReply: false,
    replyStatus: null,
    replySummary: null,
    createdAt: 0,
    updatedAt: 0,
    headless: { harness: 'codex', result: 'Done', error: null, replyError: null, steps: [] },
  }
  const list = vi.spyOn(tauri, 'listJobs').mockResolvedValueOnce([]).mockResolvedValue([job])
  const panel = render(<Jobs />)
  try {
    await act(async () => { await vi.advanceTimersByTimeAsync(0) })
    expect(screen.getByText(/No jobs yet/)).toBeInTheDocument()
    expect(list).toHaveBeenCalledTimes(1)

    await act(async () => { await vi.advanceTimersByTimeAsync(1500) })
    expect(screen.getByText('Incoming connector job')).toBeInTheDocument()

    panel.unmount()
    await act(async () => { await vi.advanceTimersByTimeAsync(1500) })
    expect(list).toHaveBeenCalledTimes(2)
  } finally {
    panel.unmount()
    vi.useRealTimers()
    vi.restoreAllMocks()
  }
})

test('headless jobs show step logs and cancel without manual status controls', async () => {
  const job: Awaited<ReturnType<typeof tauri.listJobs>>[number] = {
    id: 'job',
    intent: { source: 'webhook:github', text: 'Fix the issue', repoPath: '/repo', replyTo: null },
    plan: {
      mayPush: false,
      tasks: [{ id: 'task', role: 'writer', prompt: 'Fix it', worktreePath: '/repo-writer', branch: 'agent/writer' }],
    },
    status: 'running',
    canReply: false,
    replyStatus: null,
    replySummary: null,
    createdAt: 0,
    updatedAt: 0,
    headless: {
      harness: 'codex',
      result: null,
      error: null,
      replyError: null,
      steps: [{
        taskId: 'task',
        status: 'succeeded',
        worktreePath: '/repo-writer',
        stdout: 'harness output',
        stderr: 'diagnostic',
        error: null,
      }],
    },
  }
  vi.spyOn(tauri, 'listJobs').mockResolvedValue([job])
  const cancel = vi.spyOn(tauri, 'setJobStatus').mockResolvedValue({ replySent: false, checkWarning: null })
  try {
    render(<Jobs />)
    expect(await screen.findByText('Headless · codex')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Mark in review' })).not.toBeInTheDocument()
    fireEvent.click(screen.getByText('Log · succeeded'))
    expect(screen.getByText('harness output')).toBeInTheDocument()
    expect(screen.getByText('diagnostic')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(cancel).toHaveBeenCalledWith('job', 'cancelled', undefined))
  } finally {
    vi.restoreAllMocks()
  }
})
