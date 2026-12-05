export interface ModelPrice {
  modelId: string
  provider: string
  inputPerMtok: number
  outputPerMtok: number
  cacheReadPerMtok: number
  cacheWritePerMtok: number
}

export interface HarnessUsage {
  harnessId: string
  costUsd: number
  inputTokens: number
  outputTokens: number
  cacheReadTokens: number
  cacheWriteTokens: number
  messageCount: number
}

export interface ModelUsage {
  modelId: string
  costUsd: number
  inputTokens: number
  outputTokens: number
  cacheReadTokens: number
  cacheWriteTokens: number
}

export interface DailySpend {
  date: string
  costUsd: number
  byHarness: Record<string, number>
}

export interface UsageSummary {
  totalCostUsd: number
  monthToDateUsd: number
  totalInputTokens: number
  totalOutputTokens: number
  totalCacheReadTokens: number
  totalCacheWriteTokens: number
  byHarness: HarnessUsage[]
  byModel: ModelUsage[]
  byDay: DailySpend[]
  pricingUpdatedAt: string
}

export type QuotaPeriod =
  | { kind: 'five_hour' | 'weekly' | 'monthly' }
  | { kind: 'billing_period'; value: { day: number } }
  | { kind: 'rolling_days'; value: { days: number } }

export interface QuotaPlan {
  id: string
  account: string
  harnessId: 'claude' | 'codex' | 'opencode'
  period: QuotaPeriod
  limitUsd: number
  anchorMs: number
  enabled: boolean
  createdAt: number
}

export interface QuotaRow {
  plan: QuotaPlan
  usedUsd: number
  projectedUsd: number
  resetsAtMs: number | null
  fraction: number
  overPace: boolean
  pricedRecords: number
  unpricedRecords: number
}
