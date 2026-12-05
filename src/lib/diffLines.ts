/** A rendered diff line with its new-file line number (null for headers/context-free rows). */
export interface DiffLine {
  text: string
  /** 1-based line number in the new file, or null for hunk headers / removed lines. */
  newLine: number | null
}

const HUNK = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@/

/**
 * Maps a unified diff to renderable rows with new-file line numbers, so a
 * comment can point the agent at an exact `path:line`.
 */
export function mapDiffLines(unified: string): DiffLine[] {
  let newLine = 0
  return unified.split('\n').map((text) => {
    const hunk = HUNK.exec(text)
    if (hunk) {
      newLine = Number(hunk[1])
      return { text, newLine: null }
    }
    if (text.startsWith('+++') || text.startsWith('---') || text.startsWith('diff ')) {
      return { text, newLine: null }
    }
    if (text.startsWith('-')) {
      return { text, newLine: null } // removed line: not in the new file
    }
    const line = newLine
    newLine += 1
    return { text, newLine: line }
  })
}

/** The prompt text sent to the pane when steering a line. */
export function steerPrompt(filePath: string, line: number, comment: string): string {
  const body = comment.trim()
  if (!body) return `${filePath}:${line}`
  return `${filePath}:${line} — ${body}`
}