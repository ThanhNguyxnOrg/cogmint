import { create } from 'zustand'
import type { ApprovalEventRecord, ApprovalPolicyView, NativeApprovalPolicy } from '../types/ipc'
import { listApprovalEvents, loadApprovalPolicies, saveApprovalPolicy } from '../lib/tauri'

interface PolicyState {
  policies: Record<string, ApprovalPolicyView>
  events: ApprovalEventRecord[]
  saving: boolean
  refresh: () => Promise<void>
  save: (policy: NativeApprovalPolicy) => Promise<void>
  refreshEvents: () => Promise<void>
}

export const usePolicyStore = create<PolicyState>((set) => ({
  policies: {},
  events: [],
  saving: false,

  refresh: async () => {
    const views = await loadApprovalPolicies()
    const policies: Record<string, ApprovalPolicyView> = {}
    for (const v of views) policies[v.harnessId] = v
    set({ policies })
    void listApprovalEvents(50)
      .then((events) => set({ events }))
      .catch(() => set({ events: [] }))
  },

  save: async (policy) => {
    set({ saving: true })
    try {
      const saved = await saveApprovalPolicy(policy)
      set((s) => ({ policies: { ...s.policies, [saved.harnessId]: saved } }))
    } finally {
      set({ saving: false })
    }
  },

  refreshEvents: async () => {
    try {
      set({ events: await listApprovalEvents(50) })
    } catch {
      set({ events: [] })
    }
  },
}))