import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import * as plugins from '../../lib/plugins'
import * as tauri from '../../lib/tauri'
import { usePluginsStore, usePluginTheme } from '../../stores/usePluginsStore'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { PluginsPanel } from './PluginsPanel'

const entry = { id: 'blue', version: '1.0.0', archive: 'blue.zip', sha256: 'a'.repeat(64) }
const themeSheet = [{ permission: 'ui:theme', label: 'Use a fixed color palette', review_required: false, default_granted: true }]
const theme: plugins.InstalledPlugin = {
  manifest: {
    id: 'blue', name: 'Blue theme', version: '1.0.0', kind: 'theme',
    authors: ['Cogmint'], permissions: ['ui:theme'], description: null, repository: null,
  },
  contribution: { kind: 'theme', colors: { canvas: '#112233' } },
  enabled: true,
  dev: false,
  grants: ['ui:theme'],
  permission_sheet: themeSheet,
}

beforeEach(() => {
  Object.defineProperties(HTMLDialogElement.prototype, {
    showModal: { configurable: true, value(this: HTMLDialogElement) { this.open = true } },
    close: { configurable: true, value(this: HTMLDialogElement) { this.open = false } },
  })
  usePluginsStore.setState(usePluginsStore.getInitialState())
  useWorkspaceStore.setState(useWorkspaceStore.getInitialState())
})

afterEach(() => {
  vi.restoreAllMocks()
  Reflect.deleteProperty(HTMLDialogElement.prototype, 'showModal')
  Reflect.deleteProperty(HTMLDialogElement.prototype, 'close')
  localStorage.clear()
})

function PanelWithTheme() {
  usePluginTheme()
  return <PluginsPanel />
}

function setWorkspaceTrust(trusted: boolean) {
  act(() => useWorkspaceStore.setState({
    activeWorkspaceId: 'workspace',
    workspaces: [{
      id: 'workspace', projectId: 'project', name: 'Workspace', path: '/workspace',
      isGitRepo: false, isWorktree: false, branch: null, shellProfile: null, trusted,
    }],
  }))
}

test('reviews actual permissions before installing, then applies and removes the selected theme', async () => {
  vi.spyOn(plugins, 'listPlugins').mockResolvedValue([])
  vi.spyOn(plugins, 'loadPluginCatalog').mockResolvedValue([entry])
  const review = vi.spyOn(plugins, 'reviewPlugin').mockResolvedValue({ token: 'reviewed-archive', manifest: theme.manifest, dev: false, permission_sheet: themeSheet })
  const install = vi.spyOn(plugins, 'installPlugin').mockResolvedValue(theme)
  const toggle = vi.spyOn(plugins, 'setPluginEnabled').mockResolvedValue({ ...theme, enabled: false })
  const uninstall = vi.spyOn(plugins, 'uninstallPlugin').mockResolvedValue()
  render(<PanelWithTheme />)

  const reviewButton = await screen.findByRole('button', { name: 'Review & install' })
  fireEvent.click(reviewButton)
  let sheet = await screen.findByRole('dialog', { name: 'Review plugin permissions' })
  expect(review).toHaveBeenCalledWith('', entry)
  expect(within(sheet).getByText('(ui:theme)')).toBeInTheDocument()
  expect(install).not.toHaveBeenCalled()
  fireEvent.click(within(sheet).getByRole('button', { name: 'Cancel' }))
  expect(install).not.toHaveBeenCalled()

  fireEvent.click(reviewButton)
  sheet = await screen.findByRole('dialog', { name: 'Review plugin permissions' })
  fireEvent.click(within(sheet).getByRole('button', { name: 'Accept & install' }))
  const useTheme = await screen.findByRole('button', { name: 'Use theme' })
  expect(install).toHaveBeenCalledExactlyOnceWith('reviewed-archive', ['ui:theme'])
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('')
  fireEvent.click(useTheme)
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('#112233')
  setWorkspaceTrust(false)
  expect(screen.getByRole('button', { name: 'Use default theme' })).toBeEnabled()
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('')
  setWorkspaceTrust(true)
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('#112233')
  fireEvent.click(screen.getByRole('button', { name: 'Disable' }))
  expect(await screen.findByRole('button', { name: 'Enable' })).toBeEnabled()
  expect(toggle).toHaveBeenCalledWith('blue', false)
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('')
  fireEvent.click(screen.getByRole('button', { name: 'Uninstall' }))
  expect(await screen.findByText('No plugins installed.')).toBeInTheDocument()
  expect(uninstall).toHaveBeenCalledWith('blue')
})

test('clears the saved theme without allowing plugin activation in Restricted Mode', async () => {
  vi.spyOn(plugins, 'listPlugins').mockResolvedValue([theme])
  vi.spyOn(plugins, 'loadPluginCatalog').mockResolvedValue([])
  usePluginsStore.getState().setThemeId('blue')
  setWorkspaceTrust(false)
  render(<PanelWithTheme />)

  const reset = await screen.findByRole('button', { name: 'Use default theme' })
  expect(reset).toBeEnabled()
  fireEvent.click(reset)
  expect(localStorage.getItem('cogmint:pluginTheme')).toBeNull()
  expect(screen.getByRole('button', { name: 'Use theme' })).toBeDisabled()

  setWorkspaceTrust(true)
  expect(screen.getByRole('button', { name: 'Use theme' })).toBeEnabled()
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('')
})

test('renders pasted preview input as text rather than markup', async () => {
  const preview: plugins.InstalledPlugin = {
    manifest: { ...theme.manifest, name: 'JSON preview', kind: 'previewer', permissions: ['ui:preview'] },
    contribution: { kind: 'previewer', label: 'JSON viewer', format: 'json' },
    enabled: true,
    dev: false,
    grants: ['ui:preview'],
    permission_sheet: [{ permission: 'ui:preview', label: 'Render pasted text', review_required: false, default_granted: true }],
  }
  vi.spyOn(plugins, 'listPlugins').mockResolvedValue([preview])
  vi.spyOn(plugins, 'loadPluginCatalog').mockResolvedValue([])
  render(<PluginsPanel />)
  fireEvent.click(await screen.findByRole('button', { name: 'Open preview' }))
  const input = screen.getByLabelText('Paste JSON to preview')
  const renderPreview = screen.getByRole('button', { name: 'Render preview' })
  fireEvent.change(input, { target: { value: '<b>bold</b>' } })
  fireEvent.click(renderPreview)
  expect(screen.getByRole('alert')).toHaveTextContent('Enter valid JSON.')
  const text = '{"text":"<b>bold</b>"}'
  fireEvent.change(input, { target: { value: text } })
  fireEvent.click(renderPreview)
  const output = screen.getByText(text, { selector: 'pre' })
  expect(output).toBeInTheDocument()
  expect(output.querySelector('b')).toBeNull()
  setWorkspaceTrust(false)
  expect(screen.getByRole('button', { name: 'Close preview' })).toBeDisabled()
  expect(screen.queryByLabelText('Paste JSON to preview')).not.toBeInTheDocument()
})

test('installs a dev folder without permissions and allows the user to grant and revoke theme access', async () => {
  const devTheme = { ...theme, dev: true }
  vi.spyOn(plugins, 'listPlugins').mockResolvedValue([])
  vi.spyOn(plugins, 'loadPluginCatalog').mockResolvedValue([])
  vi.spyOn(tauri, 'pickDirectoryDialog').mockResolvedValue('/picked/blue')
  const review = vi.spyOn(plugins, 'reviewDevPlugin').mockResolvedValue({ token: 'dev-review', manifest: theme.manifest, dev: true, permission_sheet: themeSheet })
  const install = vi.spyOn(plugins, 'installPlugin').mockResolvedValue({ ...devTheme, grants: [] })
  const changeGrants = vi.spyOn(plugins, 'setPluginGrants')
    .mockResolvedValueOnce(devTheme)
    .mockResolvedValueOnce({ ...devTheme, grants: [] })
  render(<PanelWithTheme />)
  const chooseFolder = await screen.findByRole('button', { name: 'Install dev plugin' })
  await screen.findByText('No plugins installed.')
  fireEvent.click(chooseFolder)
  let sheet = await screen.findByRole('dialog', { name: 'Review plugin permissions' })
  expect(review).toHaveBeenCalledWith('/picked/blue')
  expect(within(sheet).getByText('Local development package (no catalog checksum).')).toBeInTheDocument()
  fireEvent.click(within(sheet).getByRole('checkbox', { name: /ui:theme/ }))
  fireEvent.click(within(sheet).getByRole('button', { name: 'Accept & install' }))
  const permissions = await screen.findByRole('button', { name: 'Permissions' })
  expect(install).toHaveBeenCalledExactlyOnceWith('dev-review', [])
  expect(screen.queryByRole('button', { name: 'Use theme' })).not.toBeInTheDocument()

  fireEvent.click(permissions)
  sheet = await screen.findByRole('dialog', { name: 'Manage plugin permissions' })
  fireEvent.click(within(sheet).getByRole('checkbox', { name: /ui:theme/ }))
  fireEvent.click(within(sheet).getByRole('button', { name: 'Save permissions' }))
  fireEvent.click(await screen.findByRole('button', { name: 'Use theme' }))
  expect(changeGrants).toHaveBeenNthCalledWith(1, 'blue', ['ui:theme'])
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('#112233')

  fireEvent.click(permissions)
  sheet = await screen.findByRole('dialog', { name: 'Manage plugin permissions' })
  fireEvent.click(within(sheet).getByRole('checkbox', { name: /ui:theme/ }))
  fireEvent.click(within(sheet).getByRole('button', { name: 'Save permissions' }))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Use default theme' })).not.toBeInTheDocument())
  expect(changeGrants).toHaveBeenNthCalledWith(2, 'blue', [])
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('')
})

test('shows catalog listing metadata and leaves human-reviewed permissions ungranted by default', async () => {
  vi.spyOn(plugins, 'listPlugins').mockResolvedValue([])
  vi.spyOn(plugins, 'loadPluginCatalog').mockResolvedValue([{
    ...entry, name: 'Blue theme', author: 'Cogmint', description: 'A calm blue palette', repo: 'cogmint/blue',
  }])
  vi.spyOn(plugins, 'reviewPlugin').mockResolvedValue({
    token: 'reviewed-archive',
    manifest: { ...theme.manifest, permissions: ['ui:theme', 'net:example.org'] },
    dev: false,
    permission_sheet: [
      ...themeSheet,
      { permission: 'net:example.org', label: 'Connect to example.org (not active in v1)', review_required: true, default_granted: false },
    ],
  })
  const install = vi.spyOn(plugins, 'installPlugin').mockResolvedValue(theme)
  render(<PluginsPanel />)

  const catalog = await screen.findByRole('region', { name: 'Catalog plugins' })
  expect(await within(catalog).findByText('Blue theme')).toBeInTheDocument()
  expect(within(catalog).getByText('A calm blue palette')).toBeInTheDocument()
  expect(within(catalog).getByText('github.com/cogmint/blue')).toBeInTheDocument()
  fireEvent.click(within(catalog).getByRole('button', { name: 'Review & install' }))
  const sheet = await screen.findByRole('dialog', { name: 'Review plugin permissions' })
  expect(within(sheet).getByRole('checkbox', { name: /ui:theme/ })).toBeChecked()
  expect(within(sheet).getByRole('checkbox', { name: /net:example\.org/ })).not.toBeChecked()
  expect(within(sheet).getByText('Requires human review of this exact release')).toBeInTheDocument()
  fireEvent.click(within(sheet).getByRole('button', { name: 'Accept & install' }))
  await waitFor(() => expect(install).toHaveBeenCalledExactlyOnceWith('reviewed-archive', ['ui:theme']))
})
