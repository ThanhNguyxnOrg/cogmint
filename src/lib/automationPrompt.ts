const pending = new Map<string, string>()

export function setAutomationPrompt(paneId: string, prompt: string) {
  pending.set(paneId, prompt)
}

export function hasAutomationPrompt(paneId: string) {
  return pending.has(paneId)
}

export function takeAutomationPrompt(paneId: string) {
  const prompt = pending.get(paneId)
  pending.delete(paneId)
  return prompt
}

export function automationPromptInput(prompt: string): string {
  return `\x1b[200~${prompt.replace(/\r\n?|\n/g, '\n').replace(/[\x00-\x08\x0B-\x1F\x7F-\x9F]/g, '')}\x1b[201~\r`
}
