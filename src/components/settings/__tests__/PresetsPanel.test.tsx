import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { HarnessSpec } from '../../../types/ipc'
import { emptyPreset, usePresetsStore } from '../../../stores/usePresetsStore'
import { PresetsPanel } from '../PresetsPanel'

const harnesses: HarnessSpec[] = [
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
    resolvedPath: null,
          resumeFlag: null,
  },
]

describe('PresetsPanel', () => {
  beforeEach(() => {
    usePresetsStore.setState({ presets: [], loaded: true, loadError: null })
  })
  afterEach(() => vi.restoreAllMocks())

  it('shows the empty state before any preset exists', () => {
    render(<PresetsPanel harnesses={harnesses} />)
    expect(screen.getByText(/No presets yet/i)).toBeTruthy()
  })

  it('lists saved presets and opens the editor', async () => {
    usePresetsStore.setState({
      presets: [
        {
          id: 'p1',
          name: 'Deep review',
          harnessId: 'claude',
          customArgs: ['--model', 'opus'],
          instructions: 'Review every diff line',
          worktreeMode: 'worktree',
          accentColor: '#10B981',
          createdAt: 1,
          updatedAt: 1,
        },
      ],
      loaded: true,
      loadError: null,
    })
    render(<PresetsPanel harnesses={harnesses} />)
    expect(screen.getByText('Deep review')).toBeTruthy()
    expect(screen.getByText(/worktree/)).toBeTruthy()

    fireEvent.click(screen.getByText('Edit'))
    await waitFor(() => expect(screen.getByDisplayValue('Deep review')).toBeTruthy())
  })

  it('creates a preset through the store', async () => {
    const spy = vi.spyOn(usePresetsStore.getState(), 'save')
    render(<PresetsPanel harnesses={harnesses} />)
    fireEvent.click(screen.getByText('New preset'))
    fireEvent.change(screen.getByPlaceholderText(/Deep review with fresh worktree/i), {
      target: { value: 'Quick fix' },
    })
    fireEvent.click(screen.getByText('Save preset'))

    await waitFor(() => expect(spy).toHaveBeenCalledTimes(1))
    const saved = spy.mock.calls[0][0]
    expect(saved.name).toBe('Quick fix')
    expect(saved.harnessId).toBe('claude')
  })

  it('keeps spaces while typing extra args and splits them on save', async () => {
    const spy = vi.spyOn(usePresetsStore.getState(), 'save').mockImplementation(async (preset) => preset)
    render(<PresetsPanel harnesses={harnesses} />)
    fireEvent.click(screen.getByText('New preset'))
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Quick fix' } })

    const args = screen.getByLabelText(/Extra args/)
    fireEvent.change(args, { target: { value: '--model ' } })
    expect(args).toHaveValue('--model ')
    fireEvent.change(args, { target: { value: '--model  opus --verbose ' } })
    expect(args).toHaveValue('--model  opus --verbose ')
    fireEvent.click(screen.getByText('Save preset'))

    await waitFor(() => expect(spy).toHaveBeenCalledWith(
      expect.objectContaining({ customArgs: ['--model', 'opus', '--verbose'] }),
    ))
  })

  it('closes the editor when deleting the preset being edited', async () => {
    const preset = { ...emptyPreset(), id: 'p1', name: 'Deep review', harnessId: 'claude' }
    usePresetsStore.setState({ presets: [preset] })
    render(<PresetsPanel harnesses={harnesses} />)
    fireEvent.click(screen.getByRole('button', { name: 'Edit' }))
    const save = screen.getByRole('button', { name: 'Save preset' })

    fireEvent.click(screen.getByRole('button', { name: 'Delete Deep review' }))
    expect(save).toBeDisabled()
    await waitFor(() => expect(save).not.toBeInTheDocument())
    expect(screen.queryByText('Deep review')).not.toBeInTheDocument()
  })

  it.each([
    ['disabled', [{ ...harnesses[0], id: 'custom', name: 'Custom Agent', enabled: false }], 'Custom Agent'],
    ['deleted', [], 'custom'],
  ] as const)('displays and preserves the selected harness when %s', async (_, unavailable, label) => {
    const preset = { ...emptyPreset(), id: 'p1', name: 'Deep review', harnessId: 'custom' }
    usePresetsStore.setState({ presets: [preset] })
    const save = vi.spyOn(usePresetsStore.getState(), 'save').mockImplementation(async (value) => value)
    render(<PresetsPanel harnesses={[...harnesses, ...unavailable]} />)
    fireEvent.click(screen.getByRole('button', { name: 'Edit' }))

    const select = screen.getByRole('combobox', { name: 'Harness' })
    expect(select).toHaveDisplayValue(`${label} (unavailable)`)
    expect(select).toHaveValue('custom')
    fireEvent.click(screen.getByRole('button', { name: 'Save preset' }))

    await waitFor(() => expect(save).toHaveBeenCalledWith(
      expect.objectContaining({ harnessId: 'custom' }),
    ))
  })
})