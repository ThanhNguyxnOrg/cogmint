import { create } from 'zustand'
import type { SessionEventRecord } from '../types/ipc'
import { listSessionEvents } from '../lib/tauri'

interface EvidenceState {
  events: SessionEventRecord[]
  loading: boolean
  filter: string
  setFilter: (f: string) => void
  refresh: (rescan?: boolean) => Promise<void>
}

export const useEvidenceStore = create<EvidenceState>((set, get) => ({
  events: [],
  loading: false,
  filter: '',

  setFilter: (filter) => {
    set({ filter })
    void get().refresh(false)
  },

  refresh: async (rescan = true) => {
    set({ loading: true })
    try {
      const filter = get().filter.trim()
      const events = await listSessionEvents(filter || undefined, 200, rescan)
      set({ events, loading: false })
    } catch {
      set({ events: [], loading: false })
    }
  },
}))