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
  resumeFlag: '--resume',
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
    policies: { codex: {
      harnessId: 'codex',
      policy: { kind: 'codex', enabled: true, approval: 'on-request', sandbox: 'read-only' },
      updatedAt: 0,
    } },
  })
  const save = vi.spyOn(usePolicyStore.getState(), 'save').mockResolvedValue(undefined)
  render(<ApprovalPolicyPanel harnesses={[claude, codex]} />)
  expect(screen.getByRole('option', { name: 'Codex (codex) — disabled' })).toBeEnabled()
  fireEvent.change(screen.getByRole('combobox', { name: 'Harness' }), { target: { value: 'codex' } })
  const enabled = screen.getByRole('checkbox', { name: 'Enable for codex' })
  expect(enabled).toBeChecked()
  fireEvent.click(enabled)
  fireEvent.click(screen.getByRole('button', { name: 'Save policy' }))
  expect(save).toHaveBeenCalledWith(expect.objectContaining({ kind: 'codex', enabled: false }))
})

it('saves separate Claude allow and deny lists, one complete rule per line', () => {
  const save = vi.spyOn(usePolicyStore.getState(), 'save').mockResolvedValue(undefined)
  render(<ApprovalPolicyPanel harnesses={[claude]} />)
  const allow = screen.getByRole('textbox', { name: 'Allow rules' })
  const deny = screen.getByRole('textbox', { name: 'Deny rules' })
  expect(allow).toHaveValue('')
  expect(deny).toHaveValue('')
  fireEvent.change(allow, { target: { value: 'Bash(npm run test:*)\n\n Read(./src/**)' } })
  fireEvent.change(deny, { target: { value: 'Edit' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save policy' }))
  expect(save).toHaveBeenCalledWith({
    kind: 'claude', allow: ['Bash(npm run test:*)', 'Read(./src/**)'], deny: ['Edit'],
  })
})

it('defaults Codex off and warns about never and workspace-write', () => {
  const save = vi.spyOn(usePolicyStore.getState(), 'save').mockResolvedValue(undefined)
  render(<ApprovalPolicyPanel harnesses={[{ ...claude, id: 'codex' }]} />)
  const enabled = screen.getByRole('checkbox', { name: 'Enable for codex' })
  expect(enabled).not.toBeChecked()
  expect(screen.getByRole('option', { name: /untrusted.*retired/ })).toBeDisabled()
  expect(screen.queryByRole('status')).not.toBeInTheDocument()
  fireEvent.change(screen.getByRole('combobox', { name: 'Approval policy' }), { target: { value: 'never' } })
  expect(screen.getByRole('status')).toHaveTextContent('will not ask')
  fireEvent.change(screen.getByRole('combobox', { name: 'Sandbox' }), { target: { value: 'workspace-write' } })
  expect(screen.getByRole('status')).toHaveTextContent('can modify workspace files')
  fireEvent.click(enabled)
  fireEvent.click(screen.getByRole('button', { name: 'Save policy' }))
  expect(save).toHaveBeenCalledWith({ kind: 'codex', enabled: true, approval: 'never', sandbox: 'workspace-write' })
})
