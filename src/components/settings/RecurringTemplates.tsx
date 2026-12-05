import { useEffect, useState } from 'react'
import { listRecurringTemplates, saveRecurringTemplate } from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import type { RecurringCadence, RecurringTemplateOffer } from '../../types/ipc'
import { Btn } from '../ui/Primitives'

const fieldClass = 'w-full appearance-none rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg [color-scheme:dark]'

function timeLabel(minutes: number) {
  return [Math.floor(minutes / 60), minutes % 60].map((part) => String(part).padStart(2, '0')).join(':')
}

function TemplateCard({ offer, repos }: { offer: RecurringTemplateOffer; repos: string[] }) {
  const workspaces = useWorkspaceStore((state) => state.workspaces).filter((workspace) => workspace.isGitRepo)
  const [repo, setRepo] = useState(offer.settings?.repo ?? '')
  const [workspaceId, setWorkspaceId] = useState(offer.settings?.workspaceId ?? '')
  const [cadence, setCadence] = useState(offer.settings?.cadence ?? offer.defaultCadence)
  const [time, setTime] = useState(timeLabel(offer.settings?.minuteOfDay ?? offer.defaultMinuteOfDay))
  const [enabled, setEnabled] = useState(offer.settings?.enabled ?? false)
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState('')
  const allowedRepo = repos.find((name) => name.toLowerCase() === repo.toLowerCase())
  const workspaceAvailable = workspaces.some((workspace) => workspace.id === workspaceId)
  const [hour, minute] = time.split(':').map(Number)
  const minuteOfDay = hour * 60 + minute

  const save = async (nextEnabled: boolean) => {
    setBusy(true)
    setNotice('')
    try {
      await saveRecurringTemplate({
        templateId: offer.id,
        repo: allowedRepo ?? repo,
        workspaceId,
        cadence,
        minuteOfDay: Number.isFinite(minuteOfDay) ? minuteOfDay : offer.defaultMinuteOfDay,
        enabled: nextEnabled,
      })
      setEnabled(nextEnabled)
      setNotice(nextEnabled ? 'Template saved.' : 'Template disabled.')
    } catch (error) {
      setNotice(error && typeof error === 'object' && 'message' in error ? String(error.message) : String(error))
    } finally {
      setBusy(false)
    }
  }

  return (
    <fieldset className="space-y-2 rounded-md border border-line bg-sunken/60 p-3">
      <legend className="px-1 text-[11px] font-medium text-fg">{offer.name}</legend>
      <p>{offer.description}</p>
      <p>Skill: <span className="font-mono">{offer.skill}</span></p>
      <p>GitHub events: {offer.triggers.join('; ')}.</p>
      {enabled && (!allowedRepo || !workspaceAvailable) && (
        <p>Paused: choose an available repository and workspace to resume.</p>
      )}
      <div className="grid grid-cols-2 gap-2">
        <label className="block space-y-1">
          <span>Repository</span>
          <select className={fieldClass} value={allowedRepo ?? ''} onChange={(event) => setRepo(event.target.value)}>
            <option value="">Choose an allowed repo</option>
            {Array.from(new Set(repos)).map((name) => <option key={name} value={name}>{name}</option>)}
          </select>
        </label>
        <label className="block space-y-1">
          <span>Local Git workspace</span>
          <select className={fieldClass} value={workspaceAvailable ? workspaceId : ''} onChange={(event) => setWorkspaceId(event.target.value)}>
            <option value="">Choose a workspace</option>
            {workspaces.map((workspace) => <option key={workspace.id} value={workspace.id}>{workspace.name} — {workspace.path}</option>)}
          </select>
        </label>
        <label className="block space-y-1">
          <span>Repeat</span>
          <select className={fieldClass} value={cadence} onChange={(event) => setCadence(event.target.value as RecurringCadence)}>
            <option value="daily">Daily</option>
            <option value="weekdays">Weekdays</option>
            <option value="weekly">Weekly (Monday)</option>
          </select>
        </label>
        <label className="block space-y-1">
          <span>Local time</span>
          <input className={fieldClass} type="time" value={time} onChange={(event) => setTime(event.target.value)} />
        </label>
      </div>
      <div className="flex items-center gap-2">
        <Btn variant="primary" disabled={busy || !allowedRepo || !workspaceAvailable || !Number.isFinite(minuteOfDay)} onClick={() => void save(true)}>
          {enabled ? 'Save changes' : 'Enable template'}
        </Btn>
        {enabled && <Btn variant="ghost" disabled={busy} onClick={() => void save(false)}>Disable template</Btn>}
        {notice && <span role="status">{notice}</span>}
      </div>
    </fieldset>
  )
}

export function RecurringTemplates({ repos }: { repos: string[] }) {
  const [offers, setOffers] = useState<RecurringTemplateOffer[]>([])
  const [failed, setFailed] = useState(false)

  useEffect(() => {
    let active = true
    void listRecurringTemplates().then(
      (loaded) => { if (active) setOffers(loaded) },
      () => { if (active) setFailed(true) },
    )
    return () => { active = false }
  }, [])

  return (
    <section aria-label="Recurring templates" className="space-y-2 border-t border-line pt-3 text-[10px] text-fg-2">
      <h3 className="text-[11px] font-semibold text-fg">Recurring templates</h3>
      <p>
        Enable a template to save read-only plans in Settings → Jobs on a schedule and when its subscribed
        GitHub events arrive. No agents are launched automatically. While cogmint is open, it saves at most
        one catch-up plan per missed schedule.
      </p>
      <p>Subscribe to the events for each enabled template in your GitHub webhook settings.</p>
      {failed && <p role="status">Could not load recurring templates.</p>}
      {offers.map((offer) => <TemplateCard key={offer.id} offer={offer} repos={repos} />)}
    </section>
  )
}
