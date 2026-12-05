import { useCallback, useEffect, useState } from 'react'
import { Hash, Save } from 'lucide-react'
import type { DiscordSettings } from '../../types/ipc'
import { getDiscordSettings, saveDiscordSettings } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'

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

/**
 * Discord as a work source: a slash command or a message component becomes a
 * job, and the answer is the interaction response itself.
 *
 * Every delivery is verified with Discord's own scheme — `X-Signature-Ed25519`
 * is a hex Ed25519 signature over `X-Signature-Timestamp` + the raw body,
 * checked against the app's public key from the Developer Portal — before
 * anything is parsed. The PING that validates the Interactions Endpoint URL is
 * answered `{"type":1}` only after that signature verified, so an unsigned
 * request cannot activate the endpoint the way Slack's cannot. The bot's own
 * messages never start a job.
 */
export function Discord() {
  const [settings, setSettings] = useState<DiscordSettings>(blank)
  const [channelsText, setChannelsText] = useState('')
  const [notice, setNotice] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const refresh = useCallback(async () => {
    try {
      const loaded = await getDiscordSettings()
      setSettings(loaded)
      setChannelsText(loaded.allowedChannels.join(', '))
    } catch {
      setSettings(blank())
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  const save = async () => {
    setBusy(true)
    setNotice(null)
    try {
      const next: DiscordSettings = {
        ...settings,
        allowedChannels: channelsText
          .split(',')
          .map((c) => c.trim())
          .filter(Boolean),
      }
      await saveDiscordSettings(next)
      setSettings(next)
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
          <Hash className="size-3.5" /> Discord — a command becomes a job
        </span>
        <Btn variant="ghost" onClick={refresh}>
          Reload
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Add this machine's <span className="font-mono">Interactions Endpoint URL</span> to your
        app in the Developer Portal —{' '}
        <span className="font-mono">http://YOUR-IP:7808/discord/interactions</span>. Discord
        answers its own setup with a signed <span className="font-mono">PING</span>, which is
        acknowledged with <span className="font-mono">{"{ type: 1 }"}</span> only after the
        signature verifies; a redelivery is dropped by interaction id, and the bot's own
        messages never start a job.
      </p>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">Public key</span>
        <input
          value={settings.publicKey}
          onChange={(e) => setSettings({ ...settings, publicKey: e.target.value })}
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
    </div>
  )
}