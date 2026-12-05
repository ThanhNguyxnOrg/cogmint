import { fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { usePolicyStore } from '../../../stores/usePolicyStore'
import type { HarnessSpec } from '../../../types/ipc'
import { ApprovalPolicyPanel } from '../ApprovalPolicyPanel'

const claude: HarnessSpec = {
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
}

beforeEach(() => {
  usePolicyStore.setState(usePolicyStore.getInitialState())
  vi.spyOn(usePolicyStore.getState(), 'refresh').mockResolvedValue(undefined)
})
afterEach(() => vi.restoreAllMocks())

it('shows unsupported harnesses as manual without offering approval settings', () => {
  render(<ApprovalPolicyPanel harnesses={[{ ...claude, id: 'opencode' }]} />)
  expect(screen.getByText(/no approval settings are sent/)).toBeInTheDocument()
  expect(screen.queryByRole('checkbox')).not.toBeInTheDocument()
})

it('lets users disable an existing policy for a disabled harness', () => {
  const codex = { ...claude, id: 'codex', name: 'Codex', command: 'codex', enabled: false }
  usePolicyStore.setState({
    policies: { codex: { harnessId: 'codex', enabled: true, updatedAt: 0 } },
  })
  const save = vi.spyOn(usePolicyStore.getState(), 'save').mockResolvedValue(undefined)
  render(<ApprovalPolicyPanel harnesses={[claude, codex]} />)
  expect(screen.getByRole('option', { name: 'Codex (codex) — disabled' })).toBeEnabled()
  fireEvent.change(screen.getByRole('combobox', { name: 'Harness' }), { target: { value: 'codex' } })
  const enabled = screen.getByRole('checkbox', { name: 'Enable for codex' })
  expect(enabled).toBeChecked()
  fireEvent.click(enabled)
  fireEvent.click(screen.getByRole('button', { name: 'Save policy' }))
  expect(save).toHaveBeenCalledWith(expect.objectContaining({ harnessId: 'codex', enabled: false }))
})
