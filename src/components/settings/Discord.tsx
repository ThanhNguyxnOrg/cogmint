import { useEffect, useState } from 'react'
import { getDiscordSettings, saveDiscordSettings } from '../../lib/tauri'
import type { DiscordSettings } from '../../types/ipc'
import { Btn } from '../ui/Primitives'
import { TestReplyButton, useTestReply } from './TestReplyButton'

export function Discord() {
  const [settings, setSettings] = useState<DiscordSettings | null>(null)
  const [channelsText, setChannelsText] = useState('')
  const [busy, setBusy] = useState(false)
  const testReply = useTestReply('discord')
  const [notice, setNotice] = useState<string | null>(null)

  useEffect(() => {
    void getDiscordSettings().then((settings) => {
      setSettings(settings)
      setChannelsText(settings.allowedChannels.join(', '))
    }).catch(() => setNotice('Could not load Discord settings.'))
  }, [])

  const save = async () => {
    if (!settings) return
    testReply.clear()
    setBusy(true)
    setNotice(null)
    try {
      const next = await saveDiscordSettings({
        ...settings,
        allowedChannels: channelsText.split(',').map((channel) => channel.trim()).filter(Boolean),
      })
      setSettings(next)
      setChannelsText(next.allowedChannels.join(', '))
      setNotice('Saved.')
    } catch (error) {
      setNotice(error && typeof error === 'object' && 'message' in error ? String(error.message) : String(error))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3">
      <p className="text-[10px] leading-relaxed text-fg-2">
        Set the app’s Discord Interactions Endpoint URL to your HTTPS address forwarding
        <code> /discord/interactions</code> to the local listener. Plan jobs from verified
        deliveries in Settings → Webhooks. Discord follow-ups expire after 15 minutes.
      </p>
      {settings && (
        <>
          <label className="block space-y-1 text-[11px] text-fg">
            Application public key
            <input className="block w-full rounded border border-line bg-surface px-2 py-1.5"
              value={settings.publicKey} onChange={(e) => {
                testReply.clear()
                setSettings({ ...settings, publicKey: e.target.value })
              }} />
          </label>
          <label className="block space-y-1 text-[11px] text-fg">
            Allowed channel IDs (comma separated)
            <input className="block w-full rounded border border-line bg-surface px-2 py-1.5"
              value={channelsText} onChange={(e) => setChannelsText(e.target.value)} />
          </label>
          <label className="block space-y-1 text-[11px] text-fg">
            Slash command
            <input className="block w-full rounded border border-line bg-surface px-2 py-1.5"
              value={settings.command} onChange={(e) => setSettings({ ...settings, command: e.target.value })} />
          </label>
          {([
            ['slashCommands', 'Receive slash commands'],
            ['messageComponents', 'Receive message component selections'],
            ['enabled', 'Enable the endpoint'],
          ] as const).map(([key, label]) => (
            <label key={key} className="flex items-center gap-2 text-[11px] text-fg">
              <input type="checkbox" checked={settings[key]}
                onChange={(e) => setSettings({ ...settings, [key]: e.target.checked })} />
              {label}
            </label>
          ))}
          <Btn variant="primary" disabled={busy} onClick={save}>{busy ? 'Saving…' : 'Save'}</Btn>
        </>
      )}
      {notice && <p role="status" className="text-[10px] text-fg-2">{notice}</p>}
      <TestReplyButton reply={testReply} disabled={busy || !settings} />
    </div>
  )
}
