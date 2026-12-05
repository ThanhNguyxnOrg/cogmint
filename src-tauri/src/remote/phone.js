'use strict'

const $ = (id) => document.getElementById(id)
const options = $('panes')
const output = $('output')
const keys = $('quick-keys')
const text = $('text')
const inputStatus = $('input-status')
const storageKey = 'cogmint-phone-token'
const maxOutput = 96 * 1024
const maxDraftBytes = 4000
const repairMessage = 'Re-pair this phone on your desktop to send drafts.'
let session
let requestId = 0

function sizeError(maxBytes = maxDraftBytes) {
  return 'Draft is too long. Use up to ' + maxBytes.toLocaleString() + ' bytes.'
}

function storedToken(value) {
  try {
    if (value === undefined) return localStorage.getItem(storageKey)
    if (value) localStorage.setItem(storageKey, value)
    else localStorage.removeItem(storageKey)
  } catch {
    // A private browser window may block storage.
  }
}

async function action(current, kind, args = {}) {
  const response = await fetch('/remote/action', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + current.token },
    body: JSON.stringify({ requestId: String(++requestId), action: { kind, ...args } }),
    signal: AbortSignal.timeout(6000),
  })
  if (response.status === 401) {
    if (session === current) disconnect('Token rejected. Pair the phone again on your desktop.')
    throw new Error('Token rejected.')
  }
  if (response.status === 409) throw new Error('The draft queue is full. Review drafts on your desktop.')
  if (response.status === 413) {
    const body = await response.json()
    throw new Error(sizeError(body.maxBytes))
  }
  if (response.status === 403) {
    const body = await response.json()
    throw new Error(body.reason === 'repair_required' ? repairMessage : 'This device cannot perform that action.')
  }
  if (response.status === 400) throw new Error('Enter a single line of text without control characters.')
  if (!response.ok) throw new Error('Pane unavailable. It may have closed.')
  return (await response.json()).payload
}

function showPane(current) {
  const pane = current.panes.find(({ paneId }) => paneId === options.value)
  const waiting = pane?.state === 'needs_attention'
  $('pane-detail').textContent = pane ? (waiting ? 'Waiting for input · ' : '') + pane.cwd : 'No running panes.'
  $('controls').hidden = !pane || current.scope !== 'control'
  keys.classList.toggle('waiting', waiting)
  $('keys-label').textContent = waiting ? 'Waiting for input · quick reply' : 'Terminal keys'
}

function selectPane(current, paneId) {
  current.view = { paneId, offset: 0, raw: '', truncated: false }
  output.textContent = ''
  inputStatus.textContent = ''
  text.value = ''
}

function updateList(current, data) {
  const selected = current.view.paneId
  if (JSON.stringify(current.panes) !== JSON.stringify(data.panes)) {
    options.replaceChildren(...data.panes.map((pane) => {
      const option = document.createElement('option')
      option.value = pane.paneId
      option.textContent = pane.title + (pane.state === 'needs_attention' ? ' · needs input' : '')
      return option
    }))
  }
  current.panes = data.panes
  current.scope = data.scope
  if (current.panes.some(({ paneId }) => paneId === selected)) options.value = selected
  if (options.value !== selected) selectPane(current, options.value)
  showPane(current)
}

function paintOutput(view, data) {
  const reset = data.truncated || data.nextOffset < view.offset
  view.offset = data.nextOffset
  if (!data.text && !reset) return
  const atBottom = output.scrollHeight - output.scrollTop - output.clientHeight < 32
  view.raw = (reset ? '' : view.raw) + data.text
  view.truncated = data.truncated || (!reset && view.truncated) || view.raw.length > maxOutput
  view.raw = view.raw.slice(-maxOutput)
  const plain = view.raw
    .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\|$)/g, '')
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]?/g, '')
    .replace(/\r\n/g, '\n')
    .replace(/[\x00-\x08\x0b-\x1f\x7f]/g, '')
  output.textContent = (view.truncated ? '[Showing recent output]\n' : '') + plain
  if (atBottom || reset) output.scrollTop = output.scrollHeight
}

async function poll(current) {
  if (current !== session || current.polling) return
  current.polling = true
  try {
    const data = await action(current, 'list_panes')
    if (current !== session) return
    updateList(current, data)
    $('status').textContent = data.repairRequired
      ? 'Connected · read only. ' + repairMessage
      : current.scope === 'control' ? 'Connected · control' : 'Connected · read only'
    $('connect').hidden = true
    $('disconnect').hidden = false
    $('console').hidden = false
    storedToken(current.token)
    const view = current.view
    if (!view.paneId) return
    const result = await action(current, 'read_output', { pane_id: view.paneId, since: view.offset })
    if (current === session && view === current.view) paintOutput(view, result)
  } catch (error) {
    if (session !== current) return
    $('status').textContent = 'Cannot read panes right now. Retrying…'
    $('disconnect').hidden = false
  } finally {
    current.polling = false
  }
}

function connect(token) {
  if (!/^[0-9a-f]{64}$/.test(token)) {
    $('status').textContent = 'Enter the 64-character device token shown on your desktop.'
    return
  }
  const current = { token, panes: [], view: { paneId: '', offset: 0 }, polling: false, sending: false }
  session = current
  $('status').textContent = 'Connecting…'
  void poll(current)
}

function disconnect(message = 'Disconnected.') {
  session = undefined
  storedToken(null)
  $('connect').hidden = false
  $('disconnect').hidden = true
  $('console').hidden = true
  $('status').textContent = message
  options.replaceChildren()
  output.textContent = ''
  text.value = ''
  inputStatus.textContent = ''
}

async function send(kind, args) {
  const current = session
  if (!current || current.scope !== 'control' || current.sending || !current.view.paneId) return
  if (kind === 'send_prompt' && new TextEncoder().encode(args.text).length > maxDraftBytes) {
    inputStatus.textContent = sizeError()
    return
  }
  const view = current.view
  current.sending = true
  keys.disabled = true
  $('send').disabled = true
  inputStatus.textContent = 'Queueing…'
  try {
    await action(current, kind, { pane_id: view.paneId, ...args })
    if (session === current && view === current.view) {
      if (kind === 'send_prompt' && text.value === args.text) text.value = ''
      inputStatus.textContent = 'Queued as draft — confirm on desktop.'
    }
    void poll(current)
  } catch (error) {
    if (session === current && view === current.view) {
      inputStatus.textContent = error.name === 'Error'
        ? error.message
        : 'Could not confirm queueing. Check desktop drafts before retrying.'
    }
  } finally {
    current.sending = false
    if (!session?.sending) {
      keys.disabled = false
      $('send').disabled = false
    }
  }
}

$('token-form').addEventListener('submit', (event) => {
  event.preventDefault()
  connect($('token').value.trim())
  $('token').value = ''
})
$('disconnect').addEventListener('click', () => disconnect())
options.addEventListener('change', () => {
  if (!session) return
  selectPane(session, options.value)
  showPane(session)
  void poll(session)
})
$('send-form').addEventListener('submit', (event) => {
  event.preventDefault()
  void send('send_prompt', { text: text.value })
})
for (const button of keys.querySelectorAll('button')) {
  button.addEventListener('click', () => void send('answer_input', { key: button.dataset.key }))
}
const saved = storedToken()
if (saved) connect(saved)
setInterval(() => { if (session && !document.hidden) void poll(session) }, 1600)
