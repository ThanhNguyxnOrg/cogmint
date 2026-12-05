import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { vi } from 'vitest'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { LaunchHarnessModal } from './LaunchHarnessModal'
import { emptyPreset, usePresetsStore } from '../../stores/usePresetsStore'
import { useSettingsStore } from '../../stores/useSettingsStore'

beforeEach(() => {
  useWorkspaceStore.setState({ harnesses: [{
    id: 'claude',
    name: 'Claude Code',
    mono: 'CC',
    command: 'claude',
    defaultArgs: [],
    resumeStrategy: 'exactFlag',
    resumeFlag: '--resume',
    accentColor: '#D97757',
    isBuiltin: true,
    enabled: true,
    installed: true,
    resolvedPath: '/bin/claude',
  }] })
  usePresetsStore.setState({ presets: [], loaded: false, loadError: null })
})

afterEach(() => {
  useSettingsStore.setState({ wslDistros: [] })
  vi.restoreAllMocks()
})

test('reopening the launch modal resets permission mode to Ask', async () => {
  const onLaunch = vi.fn()
  const modal = (open: boolean) => <LaunchHarnessModal open={open} onClose={() => {}} onLaunch={onLaunch} />
  const { rerender } = render(modal(true))
  fireEvent.click(screen.getByRole('button', { name: /^Yolo/ }))
  fireEvent.click(screen.getByRole('button', { name: 'Launch Claude Code' }))
  await waitFor(() => expect(onLaunch).toHaveBeenLastCalledWith(expect.objectContaining({ permissionMode: 'yolo' })))
  rerender(modal(false))
  rerender(modal(true))
  fireEvent.click(screen.getByRole('button', { name: 'Launch Claude Code' }))
  await waitFor(() => expect(onLaunch).toHaveBeenLastCalledWith(expect.objectContaining({ permissionMode: 'ask' })))
})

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
        resumeFlag: '--resume',
        accentColor: '#D97757',
        isBuiltin: true,
        enabled: true,
        installed: true,
        resolvedPath: 'C:\\Users\\Admin\\AppData\\Roaming\\npm\\claude.cmd',
      },
      {
        id: 'droid',
        name: 'Droid',
        mono: 'DR',
        command: 'droid',
        defaultArgs: [],
        resumeStrategy: 'bareRelaunch',
        resumeFlag: null,
        accentColor: '#22D3EE',
        isBuiltin: true,
        enabled: true,
        installed: false,
        resolvedPath: null,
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

test('LaunchHarnessModal refuses to launch a harness that is not on PATH', async () => {
  const harnesses = useWorkspaceStore.getState().harnesses
  useWorkspaceStore.setState({
    harnesses: [...harnesses, {
      id: 'droid',
      name: 'Droid',
      mono: 'DR',
      command: 'droid',
      defaultArgs: [],
      resumeStrategy: 'bareRelaunch',
      resumeFlag: null,
      accentColor: '#22D3EE',
      isBuiltin: true,
      enabled: true,
      installed: false,
      resolvedPath: null,
    }],
  })
  const onLaunch = vi.fn()
  render(<LaunchHarnessModal open={true} onClose={() => {}} onLaunch={onLaunch} />)

  // reveal the dimmed list, then try to launch it
  fireEvent.click(screen.getByRole('button', { name: /Not installed \(1\)/i }))
  fireEvent.click(screen.getByText('Droid'))
  fireEvent.click(screen.getByRole('button', { name: /Launch/i }))

  await waitFor(() =>
    expect(screen.getByText(/is not installed on this machine/i)).toBeInTheDocument(),
  )
  expect(onLaunch).not.toHaveBeenCalled()
  expect(screen.getByText(/choose Re-scan/)).toBeInTheDocument()
  fireEvent.click(screen.getByText('Claude Code'))
  expect(screen.queryByText(/is not installed on this machine/i)).not.toBeInTheDocument()
})

test.each([
  { shell: 'wsl:Ubuntu', isBuiltin: true, command: 'claude' },
  { shell: '', isBuiltin: false, command: './tools/agent' },
])('defers availability to the selected runtime for $command on $shell', async ({ shell, isBuiltin, command }) => {
  const [harness] = useWorkspaceStore.getState().harnesses
  useWorkspaceStore.setState({ harnesses: [{ ...harness, installed: false, resolvedPath: null, isBuiltin, command }] })
  useSettingsStore.setState({ wslDistros: ['Ubuntu'] })
  const onLaunch = vi.fn()
  render(<LaunchHarnessModal open onClose={() => {}} onLaunch={onLaunch} />)
  fireEvent.change(screen.getByLabelText('Shell Profile'), { target: { value: shell } })
  fireEvent.click(screen.getByRole('button', { name: 'Launch Claude Code' }))
  await waitFor(() => expect(onLaunch).toHaveBeenCalledWith(expect.objectContaining({
    shellProfile: shell || null,
    harness: expect.objectContaining({ command }),
  })))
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

test('loads presets on cold open and preserves saved arguments with spaces when edited', async () => {
  const preset = {
    ...emptyPreset(), id: 'p1', name: 'Deep review', harnessId: 'claude',
    customArgs: ['--prompt', 'review the diff', 'say "hi"', '', "it's safe", 'C:\\Program Files\\Cogmint\\'],
  }
  const refresh = vi.spyOn(usePresetsStore.getState(), 'refresh').mockImplementation(async () => {
    usePresetsStore.setState({ presets: [preset], loaded: true })
  })
  const onLaunch = vi.fn()
  render(<LaunchHarnessModal open onClose={() => {}} onLaunch={onLaunch} />)

  await screen.findByRole('option', { name: 'Deep review' })
  expect(refresh).toHaveBeenCalledTimes(1)
  fireEvent.change(screen.getByRole('combobox', { name: 'Preset' }), { target: { value: 'p1' } })
  const args = screen.getByRole<HTMLInputElement>('textbox', { name: /Extra CLI Args/ })
  fireEvent.change(args, { target: { value: args.value + ' --verbose "C:\\Users\\me\\x" "C:\\new\\test"' } })
  fireEvent.click(screen.getByRole('button', { name: 'Launch Claude Code' }))
  await waitFor(() => expect(onLaunch).toHaveBeenCalledWith(expect.objectContaining({
    extraArgs: [...preset.customArgs, '--verbose', 'C:\\Users\\me\\x', 'C:\\new\\test'],
  })))
})

test('reopening resets preset edits and synchronizes stored changes and deletion', async () => {
  const preset = { ...emptyPreset(), id: 'p1', name: 'Review', harnessId: 'claude', customArgs: ['--old'] }
  usePresetsStore.setState({ presets: [preset], loaded: true })
  const onLaunch = vi.fn()
  const modal = (open: boolean) => <LaunchHarnessModal open={open} onClose={() => {}} onLaunch={onLaunch} />
  const { rerender } = render(modal(true))

  const args = () => screen.getByRole('textbox', { name: /Extra CLI Args/ })
  fireEvent.change(screen.getByRole('combobox', { name: 'Preset' }), { target: { value: 'p1' } })
  fireEvent.change(args(), { target: { value: '--unsaved' } })
  rerender(modal(false))
  rerender(modal(true))
  expect(args()).toHaveValue('--old')

  act(() => usePresetsStore.setState({ presets: [{ ...preset, customArgs: ['--updated'] }] }))
  expect(args()).toHaveValue('--updated')
  rerender(modal(false))
  usePresetsStore.setState({ presets: [] })
  rerender(modal(true))
  expect(args()).toHaveValue('')
  fireEvent.click(screen.getByRole('button', { name: 'Launch Claude Code' }))
  await waitFor(() => expect(onLaunch).toHaveBeenCalledWith(expect.objectContaining({
    extraArgs: [], presetName: null,
  })))
})

test.each(['deleted', 'disabled', 'uninstalled'])('does not substitute a %s preset harness', (status) => {
  const [claude] = useWorkspaceStore.getState().harnesses
  if (status !== 'deleted') {
    useWorkspaceStore.setState({ harnesses: [
      claude, { ...claude, id: 'custom', name: 'Custom', enabled: status !== 'disabled', installed: status !== 'uninstalled' },
    ] })
  }
  usePresetsStore.setState({
    presets: [{ ...emptyPreset(), id: 'p1', name: 'Deep review', harnessId: 'custom' }],
    loaded: true,
  })
  const onLaunch = vi.fn()
  render(<LaunchHarnessModal open onClose={() => {}} onLaunch={onLaunch} />)
  fireEvent.change(screen.getByRole('combobox', { name: 'Preset' }), { target: { value: 'p1' } })
  const launch = screen.getByRole('button', { name: 'Launch Harness' })
  expect(launch).toBeDisabled()
  expect(screen.getByRole('alert')).toHaveTextContent('This preset’s harness is unavailable.')
  if (status === 'uninstalled') {
    expect(screen.getByRole('alert')).toHaveTextContent('choose Re-scan')
  } else {
    expect(screen.getByRole('alert')).not.toHaveTextContent('choose Re-scan')
  }
  fireEvent.click(launch)
  expect(onLaunch).not.toHaveBeenCalled()
})
