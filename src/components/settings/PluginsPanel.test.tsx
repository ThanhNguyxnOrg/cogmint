import { fireEvent, render, screen, within } from '@testing-library/react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import * as plugins from '../../lib/plugins'
import { usePluginsStore, usePluginTheme } from '../../stores/usePluginsStore'
import { PluginsPanel } from './PluginsPanel'

const entry = { id: 'blue', version: '1.0.0', archive: 'blue.zip', sha256: 'a'.repeat(64) }
const theme: plugins.InstalledPlugin = {
  manifest: {
    id: 'blue', name: 'Blue theme', version: '1.0.0', kind: 'theme',
    authors: ['Cogmint'], permissions: ['ui:theme'], description: null, repository: null,
  },
  contribution: { kind: 'theme', colors: { canvas: '#112233' } },
  enabled: true,
}

beforeEach(() => {
  Object.defineProperties(HTMLDialogElement.prototype, {
    showModal: { configurable: true, value(this: HTMLDialogElement) { this.open = true } },
    close: { configurable: true, value(this: HTMLDialogElement) { this.open = false } },
  })
  usePluginsStore.setState(usePluginsStore.getInitialState())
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

test('reviews actual permissions before installing, then applies and removes the selected theme', async () => {
  vi.spyOn(plugins, 'listPlugins').mockResolvedValue([])
  vi.spyOn(plugins, 'loadPluginCatalog').mockResolvedValue([entry])
  const review = vi.spyOn(plugins, 'reviewPlugin').mockResolvedValue({ token: 'reviewed-archive', manifest: theme.manifest })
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
  expect(install).toHaveBeenCalledExactlyOnceWith('reviewed-archive')
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('')
  fireEvent.click(useTheme)
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('#112233')
  fireEvent.click(screen.getByRole('button', { name: 'Disable' }))
  expect(await screen.findByRole('button', { name: 'Enable' })).toBeEnabled()
  expect(toggle).toHaveBeenCalledWith('blue', false)
  expect(document.documentElement.style.getPropertyValue('--color-canvas')).toBe('')
  fireEvent.click(screen.getByRole('button', { name: 'Uninstall' }))
  expect(await screen.findByText('No plugins installed.')).toBeInTheDocument()
  expect(uninstall).toHaveBeenCalledWith('blue')
})

test('renders pasted preview input as text rather than markup', async () => {
  const preview: plugins.InstalledPlugin = {
    manifest: { ...theme.manifest, name: 'JSON preview', kind: 'previewer', permissions: ['ui:preview'] },
    contribution: { kind: 'previewer', label: 'JSON viewer', format: 'json' },
    enabled: true,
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
})
