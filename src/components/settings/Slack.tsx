import { useCallback, useEffect, useState } from 'react'
import { MessageSquare, Save, Send } from 'lucide-react'
import type { SlackSettings } from '../../types/ipc'
import { getSlackSettings, saveSlackSettings, sendTestReply } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'

function blank(): SlackSettings {
  return {
    signingSecret: '',
    botToken: '',
    botUserId: '',
    allowedChannels: [],
    command: 'cogmint',
    mentions: true,
    channelMessages: false,
    slashCommands: true,
    enabled: false,
  }
}

/**
 * Slack as a work source: a mention or a `/cogmint` slash command becomes a job,
 * and the answer goes back into the same thread.
 *
 * Every delivery is verified with Slack's own scheme (`v0:` HMAC-hex over
 * `v0:{timestamp}:{body}`, ±5 minutes) before anything is parsed, and the setup
 * handshake is answered only after that — an unsigned request cannot activate
 * the endpoint. The bot's own replies never start a job.
 */
export function Slack() {
  const [settings, setSettings] = useState<SlackSettings>(blank)
  const [channelsText, setChannelsText] = useState('')
  const [notice, setNotice] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [testing, setTesting] = useState(false)

  const refresh = useCallback(async () => {
    try {
      const loaded = await getSlackSettings()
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
      const next: SlackSettings = {
        ...settings,
        allowedChannels: channelsText
          .split(',')
          .map((c) => c.trim())
          .filter(Boolean),
      }
      await saveSlackSettings(next)
      setSettings(next)
      setNotice('Saved. Slack will answer 200 to signed deliveries only.')
      await refresh()
    } catch (e) {
      setNotice(String(e))
    } finally {
      setBusy(false)
    }
  }

  const testReply = async () => {
    setTesting(true)
    setNotice(null)
    try {
      await sendTestReply('slack')
      setNotice('Test reply posted for the most recent Slack delivery.')
    } catch (e) {
      setNotice(String(e))
    } finally {
      setTesting(false)
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <MessageSquare className="size-3.5" /> Slack — verified deliveries for job planning
        </span>
        <Btn variant="ghost" onClick={refresh}>
          Reload
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Point your Slack app's Events API at{' '}
        <span className="font-mono">https://YOUR-HOST/slack/events</span> and its
        slash commands at <span className="font-mono">/slack/commands</span>. Each delivery is
        verified with the signing secret before it is parsed, redeliveries are
        dropped by delivery id, and the bot's own replies are ignored. Forward both HTTPS endpoints
        to the local listener (by default <span className="font-mono">127.0.0.1:7808</span>).
        Plan jobs from received deliveries in Settings → Webhooks.
      </p>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">Signing secret</span>
        <input
          value={settings.signingSecret}
          onChange={(e) => setSettings({ ...settings, signingSecret: e.target.value })}
          placeholder="8f742231b10e8888abcd99yyyzzz85a5"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">Bot token (optional, for replies)</span>
        <input
          type="password"
          autoComplete="off"
          value={settings.botToken}
          onChange={(e) => setSettings({ ...settings, botToken: e.target.value })}
          placeholder="xoxb-…"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      <div className="grid grid-cols-2 gap-2">
        <label className="block space-y-1">
          <span className="text-[10px] uppercase tracking-wide text-fg-2">Bot user id</span>
          <input
            value={settings.botUserId}
            onChange={(e) => setSettings({ ...settings, botUserId: e.target.value })}
            placeholder="U012ABCDEF"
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
      </div>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">
          Allowed channel ids (comma separated)
        </span>
        <input
          value={channelsText}
          onChange={(e) => setChannelsText(e.target.value)}
          placeholder="C012ABCDEF, C345GHIJKL"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      <div className="space-y-1.5">
        {(
          [
            ['mentions', 'Messages that mention the bot'],
            ['channelMessages', 'Any message in an allowed channel'],
            ['slashCommands', 'The slash command above'],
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
          Enable the endpoints (needs a secret, the bot id and a channel)
        </label>
      </div>

      <div className="flex items-center gap-1.5">
        <Btn variant="primary" onClick={save} disabled={busy}>
          <Save className="size-3" /> {busy ? 'Saving…' : 'Save'}
        </Btn>
        <Btn variant="secondary" onClick={testReply} disabled={testing}>
          <Send className="size-3" /> {testing ? 'Replying…' : 'Send a test reply'}
        </Btn>
      </div>

      {notice && <div className="text-[10px] text-fg-2">{notice}</div>}
    </div>
  )
}