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

it('keeps the rule field focused as the pattern changes', () => {
  render(<ApprovalPolicyPanel harnesses={[claude]} />)
  fireEvent.click(screen.getByRole('button', { name: 'Rule' }))
  const field = screen.getByRole('textbox', { name: 'Rule 1 pattern' })
  field.focus()
  fireEvent.change(field, { target: { value: 'r' } })
  expect(field).toHaveFocus()
  fireEvent.change(field, { target: { value: 'read' } })
  expect(field).toHaveFocus()
  expect(field).toHaveValue('read')
})

it('lets users disable an existing policy for a disabled harness', () => {
  const droid = { ...claude, id: 'droid', name: 'Droid', command: 'droid', enabled: false }
  usePolicyStore.setState({
    policies: { droid: { harnessId: 'droid', enabled: true, rules: [], updatedAt: 0 } },
  })
  const save = vi.spyOn(usePolicyStore.getState(), 'save').mockResolvedValue(undefined)
  render(<ApprovalPolicyPanel harnesses={[claude, droid]} />)
  expect(screen.getByRole('option', { name: 'Droid (droid) — disabled' })).toBeEnabled()
  fireEvent.change(screen.getByRole('combobox', { name: 'Harness' }), { target: { value: 'droid' } })
  const enabled = screen.getByRole('checkbox', { name: 'Enable for droid' })
  expect(enabled).toBeChecked()
  fireEvent.click(enabled)
  fireEvent.click(screen.getByRole('button', { name: 'Save policy' }))
  expect(save).toHaveBeenCalledWith(expect.objectContaining({ harnessId: 'droid', enabled: false }))
})
