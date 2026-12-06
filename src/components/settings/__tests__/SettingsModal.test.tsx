import { describe, it, expect, vi, beforeEach } from 'vitest'
import { act, render, screen, fireEvent, waitFor, within } from '@testing-library/react'
import { SettingsModal } from '../SettingsModal'
import { useWorkspaceStore } from '../../../stores/useWorkspaceStore'
import * as tauri from '../../../lib/tauri'

it('manages the active workspace and revokes saved trust by canonical path', async () => {
  const previous = useWorkspaceStore.getState()
  const workspace = {
    id: 'ws', projectId: 'p', name: 'Repo', path: '/repo', branch: null,
    isGitRepo: true, isWorktree: false, shellProfile: null, trusted: false,
  }
  const grantedWorkspace = { ...workspace, trusted: true }
  const grant = { canonicalPath: '/repo', displayPath: '/alias', trustedAt: 1 }
  const oldGrant = { canonicalPath: '/other', displayPath: '/old-alias', trustedAt: 2 }
  useWorkspaceStore.setState({ workspaces: [workspace], activeWorkspaceId: workspace.id, trustedWorkspaces: [] })
  const list = vi.spyOn(tauri, 'listTrustedWorkspaces').mockResolvedValue([oldGrant])
  const listWorkspaces = vi.spyOn(tauri, 'listWorkspaces').mockResolvedValue([grantedWorkspace])
  const trust = vi.spyOn(tauri, 'trustWorkspace').mockResolvedValue(grantedWorkspace)
  const revoke = vi.spyOn(tauri, 'revokeWorkspaceTrust').mockResolvedValue(workspace)
  const revokePath = vi.spyOn(tauri, 'revokeTrustedPath').mockResolvedValue(undefined)
  const view = render(<SettingsModal open initialTab="workspace-trust" onClose={() => {}} />)
  try {
    const active = screen.getByRole('region', { name: 'Active workspace trust' })
    expect(active).toHaveTextContent('Restricted Mode')
    await screen.findByText(oldGrant.displayPath)
    list.mockResolvedValue([grant, oldGrant])
    fireEvent.click(within(active).getByRole('button', { name: 'Trust Workspace' }))
    const revokeButton = await within(active).findByRole('button', { name: 'Revoke Workspace Trust' })
    await waitFor(() => expect(revokeButton).toBeEnabled())
    expect(trust).toHaveBeenCalledWith(workspace.id)
    listWorkspaces.mockResolvedValue([workspace])
    list.mockResolvedValue([oldGrant])
    fireEvent.click(revokeButton)
    await waitFor(() => expect(active).toHaveTextContent('Restricted Mode'))
    expect(revoke).toHaveBeenCalledWith(workspace.id)
    const oldRevoke = screen.getByRole('button', { name: 'Revoke trust for /old-alias' })
    await waitFor(() => expect(oldRevoke).toBeEnabled())
    list.mockResolvedValue([])
    fireEvent.click(oldRevoke)
    expect(await screen.findByText('No trusted workspace paths.')).toBeVisible()
    expect(revokePath).toHaveBeenCalledWith(oldGrant.canonicalPath)
  } finally {
    view.unmount()
    useWorkspaceStore.setState(previous)
    list.mockRestore()
    listWorkspaces.mockRestore()
    trust.mockRestore()
    revoke.mockRestore()
    revokePath.mockRestore()
  }
})

describe('SettingsModal Auth & API tab', () => {
  beforeEach(() => {
    useWorkspaceStore.setState({
      harnesses: [
        {
          id: 'claude',
          name: 'Claude Code',
          mono: 'CC',
          command: 'claude',
          defaultArgs: [],
          resumeStrategy: 'exactFlag',
          accentColor: '#D97757',
          isBuiltin: true,
          enabled: true,
          installed: true,
          resolvedPath: '/usr/local/bin/claude',
          resumeFlag: null,
          auth: {
            status: 'unauthenticated',
            method: 'none',
            detail: null,
            loginCommand: ['claude', 'auth', 'login'],
            apiKeyEnv: 'ANTHROPIC_API_KEY',
            baseUrlEnv: 'ANTHROPIC_BASE_URL',
            supportsOauth: true,
            authNotes: 'Run claude auth login or set ANTHROPIC_API_KEY.',
          },
        },
        {
          id: 'codex',
          name: 'Codex CLI',
          mono: 'CX',
          command: 'codex',
          defaultArgs: [],
          resumeStrategy: 'exactFlag',
          accentColor: '#10A37F',
          isBuiltin: true,
          enabled: true,
          installed: true,
          resolvedPath: '/usr/local/bin/codex',
          resumeFlag: null,
          auth: {
            status: 'authenticated',
            method: 'oauth_file',
            detail: '~/.codex/auth.json',
            loginCommand: ['codex', 'login'],
            apiKeyEnv: 'OPENAI_API_KEY',
            baseUrlEnv: 'OPENAI_BASE_URL',
            supportsOauth: true,
            authNotes: 'Run codex login or set OPENAI_API_KEY.',
          },
        },
      ],
    })
  })

  it('shows auth status, login command, and API key / base URL fields', () => {
    const onRunLoginCommand = vi.fn()
    const onClose = vi.fn()

    render(
      <SettingsModal
        open={true}
        initialTab="auth"
        initialHarnessId="claude"
        onClose={onClose}
        onRunLoginCommand={onRunLoginCommand}
      />,
    )

    expect(screen.getByText('Multi-Harness Auth & API Keys')).toBeTruthy()
    expect(screen.getByText('Not signed in')).toBeTruthy()
    expect(screen.getByText('ANTHROPIC_API_KEY')).toBeTruthy()
    expect(screen.getByText(/ANTHROPIC_BASE_URL/)).toBeTruthy()

    fireEvent.click(screen.getByRole('button', { name: /Sign In in Terminal/i }))
    expect(onRunLoginCommand).toHaveBeenCalledTimes(1)
    expect(onRunLoginCommand.mock.calls[0]?.[0]?.id).toBe('claude')
    expect(onClose).toHaveBeenCalledTimes(1)
  })

  it('renders the agent registry and MCP metadata when the Agents & MCP tab is selected', () => {
    render(<SettingsModal open onClose={vi.fn()} onRunLoginCommand={vi.fn()} />)

    fireEvent.click(screen.getByRole('button', { name: 'Agents & MCP' }))

    expect(screen.getByRole('heading', { name: 'Agents & MCP' })).toBeInTheDocument()
    expect(screen.getByText('ACP agents cogmint can spawn')).toBeInTheDocument()
    expect(screen.getByText('MCP tool metadata')).toBeInTheDocument()
  })

  it('renders the remote pairing panel when the Remote tab is selected', async () => {
    render(<SettingsModal open onClose={vi.fn()} onRunLoginCommand={vi.fn()} />)

    fireEvent.click(screen.getByRole('button', { name: 'Remote' }))

    expect(screen.getByRole('heading', { name: 'Remote' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Start pairing' })).toBeInTheDocument()
    expect(await screen.findByText('No paired devices yet.')).toBeInTheDocument()
  })

  it.each([
    ['GitHub', 'https://YOUR-HOST/github/events'],
    ['Discord', 'https://YOUR-HOST/discord/interactions'],
    ['Slack', 'https://YOUR-HOST/slack/events'],
    ['Telegram', 'https://YOUR-HOST/telegram/updates'],
  ])('renders the %s connector heading and HTTPS setup instructions', async (name, url) => {
    render(<SettingsModal open onClose={vi.fn()} />)

    await act(async () => fireEvent.click(screen.getByRole('button', { name })))

    expect(screen.getByRole('heading', { name })).toBeInTheDocument()
    expect(screen.getByText((text) => text.includes(url))).toBeInTheDocument()
  })

  it.each([
    ['slack', 'Reply bot token (chat:write)', 'saveSlackSettings', 'botToken'],
    ['github', 'Reply token (Issues or Pull requests: write)', 'saveGitHubSettings', 'token'],
  ] as const)('saves a masked reply token from the %s connector settings', async (tab, label, command, field) => {
    const save = vi.spyOn(tauri, command).mockResolvedValue()
    try {
      await act(async () => render(<SettingsModal open initialTab={tab} onClose={vi.fn()} />))
      const input = screen.getByLabelText(label)
      expect(input).toHaveAttribute('type', 'password')
      fireEvent.change(input, { target: { value: 'test-reply-token' } })
      await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Save' })))
      expect(save).toHaveBeenCalledWith(expect.objectContaining({ [field]: 'test-reply-token' }))
    } finally {
      save.mockRestore()
    }
  })

  it('requires a valid Discord public key and channel allowlist before enabling', async () => {
    const save = vi.spyOn(tauri, 'saveDiscordSettings').mockImplementation(async (settings) => settings)
    try {
      await act(async () => render(<SettingsModal open initialTab="discord" onClose={vi.fn()} />))
      const key = screen.getByLabelText('Public key')
      const button = screen.getByRole('button', { name: 'Save' })
      fireEvent.click(screen.getByLabelText(/Enable the endpoint/))
      fireEvent.change(key, { target: { value: 'ff' } })
      fireEvent.click(button)
      expect(screen.getByText(/public key must be 64 hexadecimal characters/)).toBeInTheDocument()
      expect(save).not.toHaveBeenCalled()

      const publicKey = 'ab'.repeat(32)
      fireEvent.change(key, { target: { value: ` ${publicKey} ` } })
      fireEvent.click(button)
      expect(screen.getByText(/Add at least one allowed channel/)).toBeInTheDocument()
      expect(save).not.toHaveBeenCalled()

      fireEvent.change(screen.getByLabelText(/Allowed channel ids/), {
        target: { value: ' 123456789012345678, , ' },
      })
      await act(async () => fireEvent.click(button))
      expect(save).toHaveBeenCalledWith(expect.objectContaining({
        publicKey,
        allowedChannels: ['123456789012345678'],
        enabled: true,
      }))
    } finally {
      save.mockRestore()
    }
  })

  it('shows that the GitHub private key is saved without filling the key field', async () => {
    const stored = await tauri.getGitHubSettings()
    const get = vi.spyOn(tauri, 'getGitHubSettings').mockResolvedValue({
      ...stored,
      appId: '42',
      appPrivateKeyConfigured: true,
    })
    try {
      render(<SettingsModal open initialTab="github" onClose={vi.fn()} />)
      const key = await screen.findByPlaceholderText('Private key saved — paste a new one to replace')
      expect(key).toHaveValue('')
    } finally {
      get.mockRestore()
    }
  })

  it('shows the GitHub settings validation message returned by Tauri', async () => {
    const message = 'Invalid input: Enter a numeric GitHub App ID'
    const save = vi.spyOn(tauri, 'saveGitHubSettings').mockRejectedValue({
      kind: 'invalidInput',
      message,
    })
    try {
      await act(async () => render(<SettingsModal open initialTab="github" onClose={vi.fn()} />))
      fireEvent.change(screen.getByLabelText('App ID'), { target: { value: 'invalid' } })
      fireEvent.click(screen.getByRole('button', { name: 'Save' }))
      expect(await screen.findByText(message)).toBeInTheDocument()
    } finally {
      save.mockRestore()
    }
  })

  it('rejects a short Telegram secret before saving', async () => {
    const save = vi.spyOn(tauri, 'saveTelegramSettings')
    try {
      await act(async () => render(<SettingsModal open initialTab="telegram" onClose={vi.fn()} />))
      fireEvent.change(screen.getByLabelText('Secret token'), { target: { value: 'a' } })
      fireEvent.click(screen.getByRole('button', { name: 'Save' }))

      expect(screen.getByText(/secret token must be 32–256 characters/)).toBeInTheDocument()
      expect(save).not.toHaveBeenCalled()
    } finally {
      save.mockRestore()
    }
  })

  it('refreshes the editor scan on reopen and ignores results from the closed modal', async () => {
    let finishFirst!: (editors: tauri.InstalledEditor[]) => void
    const scan = vi.spyOn(tauri, 'detectEditors')
      .mockReturnValueOnce(new Promise((resolve) => { finishFirst = resolve }))
      .mockResolvedValueOnce([{ kind: 'zed', label: 'Zed', command: '/bin/zed' }])
    try {
      const modal = (open: boolean) => <SettingsModal open={open} initialTab="editor" onClose={vi.fn()} />
      const { rerender } = render(modal(true))
      rerender(modal(false))
      rerender(modal(true))
      expect(await screen.findByText(/Installed on this machine: Zed/)).toBeInTheDocument()
      await act(async () => finishFirst([{ kind: 'cursor', label: 'Cursor', command: '/bin/cursor' }]))
      expect(screen.getByText(/Installed on this machine: Zed/)).toBeInTheDocument()
    } finally {
      scan.mockRestore()
    }
  })
})
