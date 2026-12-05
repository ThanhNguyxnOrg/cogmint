import { useCallback, useEffect, useState } from 'react'
import { GitBranch, ListChecks, Trash2 } from 'lucide-react'
import type { JobRecord, JobStatusName } from '../../types/ipc'
import { deleteJob, listJobs, setJobStatus } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'

const NEXT: Partial<Record<JobStatusName, { to: JobStatusName; label: string }[]>> = {
  planned: [{ to: 'running', label: 'Mark running' }],
  running: [{ to: 'review', label: 'Mark in review' }],
  review: [{ to: 'integrated', label: 'Mark integrated' }],
}

const ROLE_LABEL: Record<string, string> = {
  reviewer: 'review (read-only)',
  writer: 'writer (worktree)',
  integrator: 'integrate',
}

/**
 * Jobs: a verified delivery (or an automation) turned into a reviewable plan —
 * one read-only reviewer, one worktree per writer, exactly one integrator.
 * Execution of the tasks is the runner's job; this is the board a human
 * approves from.
 */
export function Jobs() {
  const [jobs, setJobs] = useState<JobRecord[]>([])
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const refresh = useCallback(async () => {
    try {
      setJobs(await listJobs())
    } catch {
      setError('Could not load plans.')
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  const advance = async (job: JobRecord, to: JobStatusName) => {
    setBusy(true)
    setError(null)
    try {
      const warning = await setJobStatus(job.id, to)
      await refresh()
      if (warning) setError(warning)
    } catch {
      setError('That status change could not be saved.')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <ListChecks className="size-3.5" /> Job plans
        </span>
        <Btn variant="ghost" onClick={refresh}>
          Refresh
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        These plans do not run. Status buttons update the record and report a check for eligible
        GitHub App deliveries. Worktree plans assign one
        proposed worktree per writer; read-only plans have no writers. Push must be selected when
        planning and the request must begin with <span className="font-mono">!push</span>.
      </p>
      {error && <p role="alert" className="text-[10px] text-fg-2">{error}</p>}

      {jobs.length === 0 && (
        <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
          No jobs yet. Verified deliveries in Settings → Webhooks can be planned into one.
        </div>
      )}

      {jobs.map((job) => (
        <div key={job.id} className="space-y-2 rounded-md border border-line bg-sunken/60 p-2.5">
          <div className="flex items-center gap-2">
            <span className="rounded bg-surface px-1.5 py-0.5 font-mono text-[9px] uppercase text-fg-2">
              {job.status}
            </span>
            <span className="font-mono text-[10px] text-fg-2">{job.intent.source}</span>
            <span className="truncate text-[11px] font-medium text-fg">{job.intent.text}</span>
            <div className="ml-auto flex items-center gap-1">
              {job.plan.mayPush && (
                <span className="rounded bg-surface px-1.5 py-0.5 text-[9px] text-fg-2">may push</span>
              )}
              {(NEXT[job.status] ?? []).map((s) => (
                <Btn key={s.to} variant="ghost" disabled={busy} onClick={() => advance(job, s.to)}>
                  {s.label}
                </Btn>
              ))}
              {(job.status === 'planned' || job.status === 'running' || job.status === 'review') && (
                <Btn
                  variant="ghost"
                  disabled={busy}
                  onClick={() => advance(job, 'cancelled')}
                >
                  Cancel
                </Btn>
              )}
              <Btn
                variant="ghost"
                onClick={async () => {
                  setError(null)
                  try {
                    await deleteJob(job.id)
                    await refresh()
                  } catch {
                    setError('Could not delete the plan.')
                  }
                }}
              >
                <Trash2 className="size-3" />
              </Btn>
            </div>
          </div>
          <p className="break-all font-mono text-[10px] text-fg-2">{job.intent.repoPath}</p>

          <div className="space-y-1 pl-1">
            {job.plan.tasks.map((t) => (
              <div key={t.id} className="flex items-start gap-2 text-[10px]">
                <span className="shrink-0 rounded bg-surface px-1.5 py-0.5 text-fg-2">
                  {ROLE_LABEL[t.role] ?? t.role}
                </span>
                <details className="min-w-0 flex-1 font-mono text-fg-2">
                  <summary>Show prompt</summary>
                  {t.worktreePath && <div className="break-all">{t.worktreePath}</div>}
                  <pre className="whitespace-pre-wrap break-all">{t.prompt}</pre>
                </details>
                {t.branch && (
                  <span className="flex shrink-0 items-center gap-1 font-mono text-fg-3">
                    <GitBranch className="size-3" />
                    {t.branch}
                  </span>
                )}
              </div>
            ))}
          </div>
        </div>
      ))}
    </div>
  )
}