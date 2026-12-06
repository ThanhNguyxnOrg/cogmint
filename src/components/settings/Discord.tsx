import { useCallback, useEffect, useState } from 'react'
import { Hash, Save } from 'lucide-react'
import type { DiscordSettings } from '../../types/ipc'
import { getDiscordSettings, saveDiscordSettings } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'
import { TestReplyButton, useTestReply } from './TestReplyButton'
import { RecurringTemplates } from './RecurringTemplates'

function blank(): DiscordSettings {
  return {
    publicKey: '',
    allowedChannels: [],
    command: 'cogmint',
    slashCommands: true,
    messageComponents: true,
    enabled: false,
  }
}

export function Discord() {
  const [settings, setSettings] = useState<DiscordSettings>(blank)
  const [channelsText, setChannelsText] = useState('')
  const [notice, setNotice] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [savedDestinations, setSavedDestinations] = useState<string[]>([])
  const testReply = useTestReply('discord')

  const refresh = useCallback(async () => {
    try {
      const loaded = await getDiscordSettings()
      setSettings(loaded)
      setSavedDestinations(loaded.enabled && /^[0-9a-fA-F]{64}$/.test(loaded.publicKey.trim())
        ? loaded.allowedChannels : [])
      setChannelsText(loaded.allowedChannels.join(', '))
    } catch {
      setSettings(blank())
      setSavedDestinations([])
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  const save = async () => {
    testReply.clear()
    const publicKey = settings.publicKey.trim()
    const allowedChannels = channelsText
      .split(',')
      .map((c) => c.trim())
      .filter(Boolean)
    if ((settings.enabled || publicKey) && !/^[0-9a-fA-F]{64}$/.test(publicKey)) {
      setNotice('Discord’s public key must be 64 hexadecimal characters.')
      return
    }
    if (settings.enabled && allowedChannels.length === 0) {
      setNotice('Add at least one allowed channel before enabling Discord.')
      return
    }
    setBusy(true)
    setNotice(null)
    try {
      const next: DiscordSettings = {
        ...settings,
        publicKey,
        allowedChannels,
      }
      setSettings(await saveDiscordSettings(next))
      setNotice('Saved. Discord will answer 200 to signed deliveries only.')
      await refresh()
    } catch (e) {
      setNotice(String(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Hash className="size-3.5" /> Discord — verified deliveries for job planning
        </span>
        <Btn variant="ghost" onClick={refresh}>
          Reload
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Add the <span className="font-mono">Interactions Endpoint URL</span> to your
        app in the Developer Portal —{' '}
        <span className="font-mono">https://YOUR-HOST/discord/interactions</span>. Forward it to
        the local listener (by default <span className="font-mono">127.0.0.1:7808</span>).
        Cogmint verifies Discord’s signed <span className="font-mono">PING</span> before
        acknowledging it. Plan jobs from received deliveries in Settings → Webhooks.
        Discord follow-up replies expire after 15 minutes.
      </p>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">Public key</span>
        <input
          value={settings.publicKey}
          onChange={(e) => {
            testReply.clear()
            setSettings({ ...settings, publicKey: e.target.value })
          }}
          placeholder="0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">Slash command</span>
        <input
          value={settings.command}
          onChange={(e) => setSettings({ ...settings, command: e.target.value })}
          placeholder="cogmint"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">
          Allowed channel ids (comma separated)
        </span>
        <input
          value={channelsText}
          onChange={(e) => setChannelsText(e.target.value)}
          placeholder="123456789012345678, 987654321098765432"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      <div className="space-y-1.5">
        {(
          [
            ['slashCommands', 'The slash command above'],
            ['messageComponents', 'A select-menu choice on a message component'],
          ] as const
        ).map(([key, label]) => (
          <label key={key} className="flex items-center gap-2 text-[11px] text-fg">
            <input
              type="checkbox"
              checked={settings[key]}
              onChange={(e) => setSettings({ ...settings, [key]: e.target.checked })}
            />
            {label}
          </label>
        ))}
        <label className="flex items-center gap-2 text-[11px] font-medium text-fg">
          <input
            type="checkbox"
            checked={settings.enabled}
            onChange={(e) => setSettings({ ...settings, enabled: e.target.checked })}
          />
          Enable the endpoint (needs a public key and a channel)
        </label>
      </div>

      <div className="flex items-center gap-1.5">
        <Btn variant="primary" onClick={save} disabled={busy}>
          <Save className="size-3" /> {busy ? 'Saving…' : 'Save'}
        </Btn>
      </div>

      {notice && <div className="text-[10px] text-fg-2">{notice}</div>}
      <TestReplyButton reply={testReply} disabled={busy} />
      {savedDestinations.length > 0 && <RecurringTemplates connector="discord" destinations={savedDestinations} />}
    </div>
  )
}
