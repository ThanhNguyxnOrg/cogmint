import { invoke } from '@tauri-apps/api/core'

export interface LinearSettings {
  enabled: boolean
  workspaceId: string
  hasWebhookSecret: boolean
  authMode: 'app' | 'apiKey' | null
  userId: string | null
}

export function getLinearSettings(): Promise<LinearSettings> {
  return invoke('get_linear_settings')
}

export function saveLinearSettings(enabled: boolean, workspaceId: string, webhookSecret: string | null): Promise<LinearSettings> {
  return invoke('save_linear_settings', { enabled, workspaceId, webhookSecret })
}

export function connectLinearOAuth(clientId: string): Promise<LinearSettings> {
  return invoke('connect_linear_oauth', { clientId })
}

export function connectLinearApiKey(apiKey: string): Promise<LinearSettings> {
  return invoke('connect_linear_api_key', { apiKey })
}

export function disconnectLinear(): Promise<LinearSettings> {
  return invoke('disconnect_linear')
}
