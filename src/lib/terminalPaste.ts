const PASTE_EVENT = 'cogmint:terminal-paste'

interface TerminalPaste {
  paneId: string
  text: string
  accept: (write: Promise<void>) => void
}

export async function pasteIntoPane(paneId: string, text: string): Promise<boolean> {
  let write: Promise<void> | undefined
  window.dispatchEvent(new CustomEvent<TerminalPaste>(PASTE_EVENT, {
    cancelable: true,
    detail: {
      paneId,
      text: text.replace(/[\x00-\x08\x0b-\x1f\x7f-\x9f]/g, ''),
      accept: (pending) => { write = pending },
    },
  }))
  if (!write) return false
  await write
  return true
}

export function onPanePaste(paneId: string, paste: (text: string) => Promise<void> | undefined): () => void {
  const listener = (event: Event) => {
    if (event.defaultPrevented) return
    const { detail } = event as CustomEvent<TerminalPaste>
    if (detail.paneId !== paneId) return
    const write = paste(detail.text)
    if (write) {
      detail.accept(write)
      event.preventDefault()
    }
  }
  window.addEventListener(PASTE_EVENT, listener)
  return () => window.removeEventListener(PASTE_EVENT, listener)
}
