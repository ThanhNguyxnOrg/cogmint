import { useEffect, useState } from 'react'
import { listRecurringTemplates, saveRecurringTemplate } from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import type { RecurringCadence, RecurringTemplateOffer, ReplyConnector } from '../../types/ipc'
import { Btn } from '../ui/Primitives'

const fieldClass = 'w-full appearance-none rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg [color-scheme:dark]'

function timeLabel(minutes: number) {
  return [Math.floor(minutes / 60), minutes % 60].map((part) => String(part).padStart(2, '0')).join(':')
}

type ConnectorOptions = { connector?: ReplyConnector; destinations: string[] }

function TemplateCard({ offer, connector = 'github', destinations }: ConnectorOptions & { offer: RecurringTemplateOffer }) {
  const workspaces = useWorkspaceStore((state) => state.workspaces)
    .filter((workspace) => workspace.isGitRepo && !workspace.unavailable)
  const [saved, setSaved] = useState(offer.settings)
  const [destination, setDestination] = useState(offer.settings?.repo ?? '')
  const [workspaceId, setWorkspaceId] = useState(offer.settings?.workspaceId ?? '')
  const [cadence, setCadence] = useState(offer.settings?.cadence ?? offer.defaultCadence)
  const [time, setTime] = useState(timeLabel(offer.settings?.minuteOfDay ?? offer.defaultMinuteOfDay))
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState('')
  const label = connector === 'github' ? 'Repository' : connector === 'telegram' ? 'Chat' : 'Channel'
  const destinationName = label.toLowerCase()
  const findAllowed = (value: string) => destinations.find((name) =>
    connector === 'github' ? name.toLowerCase() === value.toLowerCase() : name === value)
  const allowed = findAllowed(destination)
  const workspaceAvailable = workspaces.some((workspace) => workspace.id === workspaceId)
  const enabled = saved?.enabled ?? false
  const paused = saved?.enabled && (!findAllowed(saved.repo) || !workspaces.some((workspace) => workspace.id === saved.workspaceId))
  const [hour, minute] = time.split(':').map(Number)
  const minuteOfDay = hour * 60 + minute

  const save = async (nextEnabled: boolean) => {
    setBusy(true)
    setNotice('')
    try {
      const settings = {
        templateId: offer.id,
        ...(connector === 'github' ? {} : { connector }),
        repo: allowed ?? destination,
        workspaceId,
        cadence,
        minuteOfDay: Number.isFinite(minuteOfDay) ? minuteOfDay : offer.defaultMinuteOfDay,
        enabled: nextEnabled,
      }
      await saveRecurringTemplate(settings)
      setSaved(nextEnabled ? settings : saved && { ...saved, enabled: false })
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
      {connector === 'github'
        ? <p>GitHub events: {offer.triggers.join('; ')}.</p>
        : <p>In a message or command Cogmint accepts, start the instruction with <code>template {offer.id}</code>, then supply any relevant details.</p>}
      {paused && (
        <p>Paused: choose an available {destinationName} and workspace to resume.</p>
      )}
      {enabled && !paused && (!allowed || !workspaceAvailable) && (
        <p>Choose an available {destinationName} and workspace to save changes.</p>
      )}
      <div className="grid grid-cols-2 gap-2">
        <label className="block space-y-1">
          <span>{label}</span>
          <select className={fieldClass} value={allowed ?? ''} onChange={(event) => setDestination(event.target.value)}>
            <option value="">Choose an allowed {connector === 'github' ? 'repo' : destinationName}</option>
            {Array.from(new Set(destinations)).map((name) => <option key={name} value={name}>{name}</option>)}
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
        <Btn variant="primary" disabled={busy || !allowed || !workspaceAvailable || !Number.isFinite(minuteOfDay)} onClick={() => void save(true)}>
          {enabled ? 'Save changes' : 'Enable template'}
        </Btn>
        {enabled && <Btn variant="ghost" disabled={busy} onClick={() => void save(false)}>Disable template</Btn>}
        {notice && <span role="status">{notice}</span>}
      </div>
    </fieldset>
  )
}

export function RecurringTemplates({ connector = 'github', destinations }: ConnectorOptions) {
  const [offers, setOffers] = useState<RecurringTemplateOffer[]>([])
  const [failed, setFailed] = useState(false)
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    let active = true
    void listRecurringTemplates(connector).then(
      (loaded) => { if (active) { setOffers(loaded); setFailed(false) } },
      () => { if (active) setFailed(true) },
    )
    return () => { active = false }
  }, [attempt, connector])

  return (
    <section aria-label="Recurring templates" className="space-y-2 border-t border-line pt-3 text-[10px] text-fg-2">
      <h3 className="text-[11px] font-semibold text-fg">Recurring templates</h3>
      <p>
        Enable a template to save read-only plans in Settings → Jobs on a schedule and when{' '}
        {connector === 'github' ? 'its subscribed GitHub events arrive' : 'you request it from the selected chat or channel'}.
        No agents are launched automatically. While cogmint is open, it saves at most
        one catch-up plan per missed schedule.
      </p>
      {connector === 'github' && <p>Subscribe to the events for each enabled template in your GitHub webhook settings.</p>}
      {failed && (
        <div className="flex items-center gap-2">
          <p role="status">Could not load recurring templates.</p>
          <Btn variant="ghost" onClick={() => { setFailed(false); setAttempt((value) => value + 1) }}>
            Retry loading templates
          </Btn>
        </div>
      )}
      {offers.map((offer) => <TemplateCard key={`${connector}:${offer.id}`} offer={offer} connector={connector} destinations={destinations} />)}
    </section>
  )
}
