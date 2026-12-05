import { useEffect } from 'react'
import { create } from 'zustand'
import { canUsePlugin, listPlugins, type InstalledPlugin } from '../lib/plugins'
import { useWorkspaceStore } from './useWorkspaceStore'

const CATALOG_KEY = 'cogmint:pluginCatalog'
const THEME_KEY = 'cogmint:pluginTheme'
const THEME_COLORS = ['canvas', 'rail', 'raised', 'hover', 'sunken', 'fg', 'fg-2', 'fg-3', 'cobalt', 'cobalt-hover', 'mint']

function readSetting(key: string): string {
  try {
    return localStorage.getItem(key) ?? ''
  } catch {
    return ''
  }
}

function saveSetting(key: string, value: string) {
  try {
    if (value) localStorage.setItem(key, value)
    else localStorage.removeItem(key)
  } catch {
    // Keep the current setting when storage is unavailable.
  }
}

interface PluginsState {
  catalogSource: string
  themeId: string
  installed: InstalledPlugin[]
  setCatalogSource: (source: string) => void
  setThemeId: (id: string) => void
  setInstalled: (plugins: InstalledPlugin[]) => void
  updatePlugin: (id: string, plugin?: InstalledPlugin) => void
}

export const usePluginsStore = create<PluginsState>((set) => ({
  catalogSource: readSetting(CATALOG_KEY),
  themeId: readSetting(THEME_KEY),
  installed: [],
  setCatalogSource: (catalogSource) => {
    saveSetting(CATALOG_KEY, catalogSource)
    set({ catalogSource })
  },
  setThemeId: (themeId) => {
    saveSetting(THEME_KEY, themeId)
    set({ themeId })
  },
  setInstalled: (installed) => set({ installed }),
  updatePlugin: (id, plugin) =>
    set((state) => {
      const installed = state.installed.filter((item) => item.manifest.id !== id)
      if (plugin) installed.push(plugin)
      installed.sort((a, b) => a.manifest.id.localeCompare(b.manifest.id))
      if (state.themeId === id && (!plugin || !canUsePlugin(plugin, 'ui:theme'))) {
        saveSetting(THEME_KEY, '')
        return { installed, themeId: '' }
      }
      return { installed }
    }),
}))

export function usePluginActivationAllowed() {
  return useWorkspaceStore((state) => state.activeWorkspaceId === null ||
    state.workspaces.find((workspace) => workspace.id === state.activeWorkspaceId)?.trusted === true)
}

export function usePluginTheme() {
  const activationAllowed = usePluginActivationAllowed()
  const theme = usePluginsStore((state) => {
    const plugin = state.installed.find((item) => item.manifest.id === state.themeId && canUsePlugin(item, 'ui:theme'))
    return plugin?.contribution.kind === 'theme' ? plugin.contribution : undefined
  })

  useEffect(() => {
    const initial = usePluginsStore.getState().installed
    let current = true
    void listPlugins().then((installed) => {
      const store = usePluginsStore.getState()
      if (current && store.installed === initial) store.setInstalled(installed)
    }, () => {})
    return () => { current = false }
  }, [])

  useEffect(() => {
    if (!activationAllowed || !theme) return
    const style = document.documentElement.style
    const applied: string[] = []
    for (const color of THEME_COLORS) {
      const value = theme.colors[color]
      if (value && /^#[\da-f]{6}$/i.test(value)) {
        const property = `--color-${color}`
        style.setProperty(property, value)
        applied.push(property)
      }
    }
    return () => { applied.forEach((property) => style.removeProperty(property)) }
  }, [activationAllowed, theme])
}
