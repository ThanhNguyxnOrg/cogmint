import { invoke } from '@tauri-apps/api/core'
import { isTauriRuntime } from './tauri'

export interface CatalogEntry {
  id: string
  version: string
  archive: string
  sha256: string
  name?: string
  author?: string
  description?: string
  repo?: string
}

export interface PermissionRequest {
  permission: string
  label: string
  review_required: boolean
  default_granted: boolean
}

interface PluginManifest {
  id: string
  version: string
  name: string
  kind: 'theme' | 'previewer'
  authors: string[]
  description: string | null
  repository: string | null
  permissions: string[]
}

export interface PluginReview {
  token: string
  manifest: PluginManifest
  dev: boolean
  permission_sheet: PermissionRequest[]
}

export type ThemeContribution = {
  kind: 'theme'
  colors: Record<string, string>
}

export interface InstalledPlugin {
  manifest: PluginManifest
  contribution: ThemeContribution | { kind: 'previewer'; label: string; format: 'text' | 'json' }
  enabled: boolean
  dev: boolean
  grants: string[]
  permission_sheet: PermissionRequest[]
}

export function canUsePlugin(plugin: InstalledPlugin, permission: 'ui:theme' | 'ui:preview'): boolean {
  return plugin.enabled && plugin.grants.includes(permission)
}

export function loadPluginCatalog(source: string): Promise<CatalogEntry[]> {
  return isTauriRuntime() ? invoke('plugin_catalog', { source }) : Promise.resolve([])
}

export function listPlugins(): Promise<InstalledPlugin[]> {
  return isTauriRuntime() ? invoke('list_plugins') : Promise.resolve([])
}

export function reviewPlugin(source: string, entry: CatalogEntry): Promise<PluginReview> {
  return invoke('review_plugin', { source, entry })
}

export function reviewDevPlugin(directory: string): Promise<PluginReview> {
  return invoke('review_dev_plugin', { directory })
}

export function installPlugin(token: string, grants: string[]): Promise<InstalledPlugin> {
  return invoke('install_plugin', { token, grants })
}

export function setPluginGrants(id: string, grants: string[]): Promise<InstalledPlugin> {
  return invoke('set_plugin_grants', { id, grants })
}

export function setPluginEnabled(id: string, enabled: boolean): Promise<InstalledPlugin> {
  return invoke('set_plugin_enabled', { id, enabled })
}

export function uninstallPlugin(id: string): Promise<void> {
  return invoke('uninstall_plugin', { id })
}
