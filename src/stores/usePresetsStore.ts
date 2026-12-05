import { create } from 'zustand'
import type { SessionPresetRecord } from '../types/ipc'
import {
  deleteSessionPreset,
  listSessionPresets,
  upsertSessionPreset,
} from '../lib/tauri'

export function emptyPreset(): SessionPresetRecord {
  return {
    id: '',
    name: '',
    harnessId: '',
    customArgs: [],
    instructions: '',
    worktreeMode: 'none',
    accentColor: '#64748B',
    createdAt: 0,
    updatedAt: 0,
  }
}

interface PresetsState {
  presets: SessionPresetRecord[]
  loaded: boolean
  loadError: string | null
  refresh: () => Promise<void>
  save: (preset: SessionPresetRecord) => Promise<SessionPresetRecord>
  remove: (id: string) => Promise<void>
}

export const usePresetsStore = create<PresetsState>((set) => ({
  presets: [],
  loaded: false,
  loadError: null,

  refresh: async () => {
    try {
      const presets = await listSessionPresets()
      set({ presets, loaded: true, loadError: null })
    } catch (err) {
      set({ loadError: err instanceof Error ? err.message : String(err) })
    }
  },

  save: async (preset) => {
    const saved = await upsertSessionPreset(preset)
    const presets = await listSessionPresets()
    set({ presets, loaded: true, loadError: null })
    return saved
  },

  remove: async (id) => {
    await deleteSessionPreset(id)
    set((s) => ({ presets: s.presets.filter((p) => p.id !== id) }))
  },
}))