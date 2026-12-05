import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { LaunchHarnessModal } from './LaunchHarnessModal'
import { usePresetsStore } from '../../stores/usePresetsStore'

test('LaunchHarnessModal shows only installed harnesses by default and hides uninstalled until toggled', () => {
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
        resolvedPath: 'C:\\Users\\Admin\\AppData\\Roaming\\npm\\claude.cmd',
          resumeFlag: null,
      },
      {
        id: 'droid',
        name: 'Droid',
        mono: 'DR',
        command: 'droid',
        defaultArgs: [],
        resumeStrategy: 'bareRelaunch',
        accentColor: '#22D3EE',
        isBuiltin: true,
        enabled: true,
        installed: false,
        resolvedPath: null,
          resumeFlag: null,
      },
    ],
  })

  render(<LaunchHarnessModal open={true} onClose={() => {}} onLaunch={() => {}} />)

  expect(screen.getByText('1 detected')).toBeInTheDocument()
  expect(screen.getByText('Claude Code')).toBeInTheDocument()
  expect(screen.queryByText('Droid')).not.toBeInTheDocument()

  fireEvent.click(screen.getByRole('button', { name: /Not installed \(1\)/i }))
  expect(screen.getByText('Droid')).toBeInTheDocument()
})

test('LaunchHarnessModal applies a session preset to the launch form', async () => {
  usePresetsStore.setState({
    presets: [
      {
        id: 'p1',
        name: 'Deep review',
        harnessId: 'claude',
        customArgs: ['--model', 'opus'],
        instructions: 'Review every diff line',
        worktreeMode: 'none',
        accentColor: '#10B981',
        createdAt: 1,
        updatedAt: 1,
      },
    ],
    loaded: true,
    loadError: null,
  })
  render(<LaunchHarnessModal open onClose={() => {}} onLaunch={() => {}} />)
  fireEvent.change(screen.getByDisplayValue('— none —'), { target: { value: 'p1' } })
  await waitFor(() => expect(screen.getByDisplayValue('--model opus')).toBeTruthy())
})
