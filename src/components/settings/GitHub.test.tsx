import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { GitHub } from './GitHub'

test('the access token field and the test reply button close the round trip', async () => {
  vi.spyOn(tauri, 'getGitHubSettings').mockResolvedValue({
    webhookSecret: "It's a Secret to Everybody",
    token: 'github_pat_saved',
    botLogin: 'cogmint[bot]',
    allowedRepos: ['octocat/hello-world'],
    command: '/cogmint',
    issueAssigned: true,
    issueCommand: true,
    pullRequestReview: true,
    enabled: true,
  })
  const reply = vi.spyOn(tauri, 'sendTestReply').mockResolvedValue(undefined)
  try {
    render(<GitHub />)
    const token = await screen.findByPlaceholderText('github_pat_…')
    expect((token as HTMLInputElement).value).toBe('github_pat_saved')

    fireEvent.click(screen.getByRole('button', { name: 'Send a test reply' }))
    await waitFor(() => expect(reply).toHaveBeenCalledWith('github'))
    expect(await screen.findByText(/Test reply posted/)).toBeInTheDocument()
  } finally {
    vi.restoreAllMocks()
  }
})