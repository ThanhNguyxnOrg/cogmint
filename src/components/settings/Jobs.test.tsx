import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { test, vi } from 'vitest'
import type { JobRecord } from '../../types/ipc'
import * as tauri from '../../lib/tauri'
import { Jobs } from './Jobs'

test('headless jobs show step logs and cancel without manual status controls', async () => {
  const job: JobRecord = {
    id: 'job',
    intent: { source: 'webhook:github', text: 'Fix the issue', repoPath: '/repo' },
    plan: {
      mayPush: false,
      tasks: [{ id: 'task', role: 'writer', prompt: 'Fix it', worktreePath: '/repo-writer', branch: 'agent/writer' }],
    },
    status: 'running',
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
  const cancel = vi.spyOn(tauri, 'setJobStatus').mockResolvedValue()
  try {
    render(<Jobs />)
    expect(await screen.findByText('Headless · codex')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Mark in review' })).not.toBeInTheDocument()
    fireEvent.click(screen.getByText('Log · succeeded'))
    expect(screen.getByText('harness output')).toBeInTheDocument()
    expect(screen.getByText('diagnostic')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    await waitFor(() => expect(cancel).toHaveBeenCalledWith('job', 'cancelled'))
  } finally {
    vi.restoreAllMocks()
  }
})
