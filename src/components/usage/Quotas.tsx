import { useCallback, useEffect, useState } from 'react'
import { Gauge, Plus, Trash2 } from 'lucide-react'
import type { QuotaPeriod, QuotaPlan, QuotaRow, UsageSummary } from '../../types/usage'
import {
  deleteQuotaPlan,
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

const PERIODS: Array<{ value: QuotaPeriod['kind']; label: string }> = [
  { value: 'five_hour', label: '5-hour window' },
  { value: 'weekly', label: 'Weekly window' },
  { value: 'monthly', label: 'Calendar month' },
  { value: 'billing_period', label: 'Billing period (day of month)' },
  { value: 'rolling_days', label: 'Rolling window (days)' },
]

const HARNESSES = { claude: 'Claude Code', codex: 'Codex', opencode: 'OpenCode' } as const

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
    harnessId: 'claude' as QuotaPlan['harnessId'],
    period: 'monthly' as QuotaPeriod['kind'],
    billingDay: 1,
    rollingDays: 30,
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
export function Quotas({ summary }: { summary: UsageSummary | null }) {
  const [rows, setRows] = useState<QuotaRow[]>([])
  const [draft, setDraft] = useState<ReturnType<typeof blank> | null>(null)
  const [notice, setNotice] = useState<string | null>(null)

  const refresh = useCallback(async () => {
    try {
      setRows(await quotaStatus())
    } catch {
      setNotice('Could not load quota plans.')
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh, summary])

  const save = async () => {
    if (!draft) return
    const { period: kind, billingDay, rollingDays, ...plan } = draft
    const period: QuotaPeriod = kind === 'billing_period'
      ? { kind, value: { day: billingDay } }
      : kind === 'rolling_days' ? { kind, value: { days: rollingDays } } : { kind }
    try {
      await saveQuotaPlan({ ...plan, id: `quota-${crypto.randomUUID()}`, account: plan.account.trim(), period })
      setDraft(null)
      setNotice('Saved.')
      await refresh()
    } catch (err) {
      setNotice(err && typeof err === 'object' && 'message' in err ? String(err.message) : String(err))
    }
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
        Estimates use cached usage for the selected harness at your configured rates, not a provider
        meter. Account labels do not separate accounts that use the same harness. Calendar and
        billing windows reset at midnight UTC; rolling windows have no fixed reset.
      </p>

      {notice && <div className="text-[10px] text-fg-2">{notice}</div>}

      {rows.map((r) => {
        const pct = Math.min(100, Math.round(r.fraction * 100))
        return (
          <div key={r.plan.id} className="space-y-1.5 rounded-md border border-line bg-sunken/60 p-2.5">
            <div className="flex items-center gap-2">
              <span className="text-[11px] font-medium text-fg">{r.plan.account}</span>
              <span className="text-[10px] text-fg-2">{HARNESSES[r.plan.harnessId]}</span>
              <span className="text-[10px] text-fg-2">{PERIOD_LABEL[r.plan.period.kind] ?? r.plan.period.kind}</span>
              {!r.plan.enabled && <span className="text-[10px] text-fg-2">(paused)</span>}
              <div className="ml-auto flex items-center gap-1.5 text-[10px] text-fg-2">
                <span>
                  {usd(r.usedUsd)} / {usd(r.plan.limitUsd)}
                </span>
                {r.resetsAtMs !== null && <span>· resets in {countdown(r.resetsAtMs)}</span>}
                <Btn
                  variant="ghost"
                  onClick={async () => {
                    try {
                      await deleteQuotaPlan(r.plan.id)
                      setNotice(null)
                      await refresh()
                    } catch {
                      setNotice('Could not delete the quota plan.')
                    }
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
                {r.resetsAtMs !== null && `Pace: ${usd(r.projectedUsd)} by reset`}
                {r.overPace && <span className="text-amber-500">{r.resetsAtMs === null ? 'Over the limit' : ' — projected over the limit'}</span>}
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
              onChange={(e) => setDraft({ ...draft, period: e.target.value as QuotaPeriod['kind'] })}
              className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
            >
              {PERIODS.map((p) => (
                <option key={p.value} value={p.value}>
                  {p.label}
                </option>
              ))}
            </select>
          </label>
          <label className="block space-y-1">
            Metered harness
            <select value={draft.harnessId} onChange={(e) => setDraft({ ...draft, harnessId: e.target.value as QuotaPlan['harnessId'] })}>
              {Object.entries(HARNESSES).map(([id, label]) => <option key={id} value={id}>{label}</option>)}
            </select>
          </label>
          {draft.period === 'billing_period' && (
            <label className="block space-y-1">
              Billing day (UTC)
              <input type="number" min={1} max={31} value={draft.billingDay}
                onChange={(e) => setDraft({ ...draft, billingDay: Number(e.target.value) })} />
            </label>
          )}
          {draft.period === 'rolling_days' && (
            <label className="block space-y-1">
              Rolling days
              <input type="number" min={1} max={90} value={draft.rollingDays}
                onChange={(e) => setDraft({ ...draft, rollingDays: Number(e.target.value) })} />
            </label>
          )}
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