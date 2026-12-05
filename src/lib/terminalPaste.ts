const PASTE_EVENT = 'cogmint:terminal-paste'

interface TerminalPaste {
  paneId: string
  text: string
}

export function pasteIntoPane(paneId: string, text: string): boolean {
  return !window.dispatchEvent(new CustomEvent<TerminalPaste>(PASTE_EVENT, {
    cancelable: true,
    detail: { paneId, text: text.replace(/[\x00-\x09\x0b-\x1f\x7f-\x9f]/g, '') },
  }))
}

export function onPanePaste(paneId: string, paste: (text: string) => boolean): () => void {
  const listener = (event: Event) => {
    const { detail } = event as CustomEvent<TerminalPaste>
    if (detail.paneId === paneId && paste(detail.text)) event.preventDefault()
  }
  window.addEventListener(PASTE_EVENT, listener)
  return () => window.removeEventListener(PASTE_EVENT, listener)
}
