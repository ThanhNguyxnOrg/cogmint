import { useCallback, useEffect, useState } from 'react'
import { Gauge, Plus, Trash2 } from 'lucide-react'
import type { QuotaRow } from '../../types/usage'
import {
  deleteQuotaPlan,
  listQuotaPlans,
  quotaStatus,
  saveQuotaPlan,
} from '../../lib/tauri'
import { Btn } from '../ui/Primitives'

const PERIOD_LABEL: Record<string, string> = {
  five_hour: '5-hour window',
  weekly: 'weekly window',
  monthly: 'calendar month',
  billing_period: 'billing period',
  rolling_days: 'rolling window',
}

const PERIODS: Array<{ value: string; label: string }> = [
  { value: 'five_hour', label: '5-hour window' },
  { value: 'weekly', label: 'Weekly window' },
  { value: 'monthly', label: 'Calendar month' },
  { value: 'billing_period', label: 'Billing period (day of month)' },
  { value: 'rolling_days', label: 'Rolling window (days)' },
]

function countdown(ms: number): string {
  if (!ms) return '—'
  const diff = ms - Date.now()
  if (diff <= 0) return 'resetting'
  const h = Math.floor(diff / 3_600_000)
  const m = Math.floor((diff % 3_600_000) / 60_000)
  if (h >= 24) return `${Math.floor(h / 24)}d ${h % 24}h`
  return `${h}h ${m}m`
}

function usd(v: number): string {
  return `$${v.toFixed(2)}`
}

function blank() {
  return {
    id: '',
    account: '',
    period: 'monthly' as string,
    limitUsd: 50,
    anchorMs: Date.now(),
    enabled: true,
    createdAt: Date.now(),
  }
}

/**
 * Subscription quotas, metered locally: measured spend inside the current
 * window, the pace projection to the reset, and the countdown. The limit is
 * what you declare — this never reads a provider's dashboard, and every figure
 * is an estimate at your configured rates.
 */
export function Quotas() {
  const [rows, setRows] = useState<QuotaRow[]>([])
  const [draft, setDraft] = useState<ReturnType<typeof blank> | null>(null)
  const [notice, setNotice] = useState<string | null>(null)

  const refresh = useCallback(async () => {
    try {
      setRows(await quotaStatus())
    } catch {
      setRows([])
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  const save = async () => {
    if (!draft) return
    const plans = await listQuotaPlans().catch(() => [])
    const existing = plans.find((p) => p.id === draft.id)
    await saveQuotaPlan({
      id: existing?.id ?? `quota-${crypto.randomUUID()}`,
      account: draft.account.trim() || 'Unnamed plan',
      period:
        draft.period === 'billing_period'
          ? { billing_period: 1 }
          : draft.period === 'rolling_days'
            ? { rolling_days: 30 }
            : draft.period,
      limitUsd: Number(draft.limitUsd) || 0,
      anchorMs: existing?.anchorMs ?? Date.now(),
      enabled: draft.enabled,
      createdAt: existing?.createdAt ?? Date.now(),
    })
    setDraft(null)
    setNotice('Saved.')
    await refresh()
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Gauge className="size-3.5" /> Quotas — metered locally, never scraped
        </span>
        <Btn variant="ghost" onClick={() => setDraft(blank())}>
          <Plus size={12} /> New plan
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Each plan tracks one allowance over its own window — Claude has both a 5-hour and a weekly
        window, Copilot resets monthly, Cursor pools weekly. Spend is summed from your own agents'
        token usage at your configured rates; the limit is what you declare. Figures are estimates.
      </p>

      {notice && <div className="text-[10px] text-fg-2">{notice}</div>}

      {rows.map((r) => {
        const pct = Math.min(100, Math.round(r.fraction * 100))
        return (
          <div key={r.plan.id} className="space-y-1.5 rounded-md border border-line bg-sunken/60 p-2.5">
            <div className="flex items-center gap-2">
              <span className="text-[11px] font-medium text-fg">{r.plan.account}</span>
              <span className="text-[10px] text-fg-2">{PERIOD_LABEL[r.plan.period.kind] ?? r.plan.period.kind}</span>
              {!r.plan.enabled && <span className="text-[10px] text-fg-2">(paused)</span>}
              <div className="ml-auto flex items-center gap-1.5 text-[10px] text-fg-2">
                <span>
                  {usd(r.usedUsd)} / {usd(r.plan.limitUsd)}
                </span>
                <span>· resets in {countdown(r.resetsAtMs)}</span>
                <Btn
                  variant="ghost"
                  onClick={async () => {
                    await deleteQuotaPlan(r.plan.id)
                    await refresh()
                  }}
                >
                  <Trash2 className="size-3" />
                </Btn>
              </div>
            </div>
            <div className="h-1.5 w-full overflow-hidden rounded-full bg-surface">
              <div
                className={`h-full ${r.overPace ? 'bg-amber-500' : 'bg-emerald-500'}`}
                style={{ width: `${pct}%` }}
              />
            </div>
            <div className="flex items-center justify-between text-[10px] text-fg-2">
              <span>
                pace: {usd(r.projectedUsd)} by reset
                {r.overPace && <span className="text-amber-500"> — projected over the limit</span>}
              </span>
              {r.unpricedRecords > 0 && (
                <span>{r.unpricedRecords} message(s) had no price card and are not counted</span>
              )}
            </div>
          </div>
        )
      })}

      {rows.length === 0 && !draft && (
        <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
          No plans yet. Add one — say a Claude Max 5-hour window with your declared allowance.
        </div>
      )}

      {draft && (
        <div className="space-y-2.5 rounded-md border border-line bg-sunken/80 p-3">
          <div className="grid grid-cols-2 gap-2">
            <label className="block space-y-1">
              <span className="text-[10px] uppercase tracking-wide text-fg-2">Account label</span>
              <input
                value={draft.account}
                onChange={(e) => setDraft({ ...draft, account: e.target.value })}
                placeholder="Claude Max"
                className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
              />
            </label>
            <label className="block space-y-1">
              <span className="text-[10px] uppercase tracking-wide text-fg-2">Declared limit (USD)</span>
              <input
                type="number"
                value={draft.limitUsd}
                onChange={(e) => setDraft({ ...draft, limitUsd: Number(e.target.value) })}
                className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
              />
            </label>
          </div>
          <label className="block space-y-1">
            <span className="text-[10px] uppercase tracking-wide text-fg-2">Window</span>
            <select
              value={draft.period}
              onChange={(e) => setDraft({ ...draft, period: e.target.value })}
              className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
            >
              {PERIODS.map((p) => (
                <option key={p.value} value={p.value}>
                  {p.label}
                </option>
              ))}
            </select>
          </label>
          <div className="flex items-center gap-1.5">
            <Btn variant="primary" onClick={save}>
              Save plan
            </Btn>
            <Btn variant="ghost" onClick={() => setDraft(null)}>
              Cancel
            </Btn>
          </div>
        </div>
      )}
    </div>
  )
}