import { describe, expect, test } from 'vitest'
import { mapDiffLines, steerPrompt } from './diffLines'

describe('mapDiffLines', () => {
  test('assigns new-file line numbers and skips headers/removals', () => {
    const diff = [
      'diff --git a/src/main.rs b/src/main.rs',
      '--- a/src/main.rs',
      '+++ b/src/main.rs',
      '@@ -1,4 +1,5 @@',
      ' fn main() {',
      '-    old();',
      '+    new();',
      '+    extra();',
      ' }',
    ].join('\n')
    const rows = mapDiffLines(diff)
    // headers -> null
    expect(rows[0].newLine).toBeNull()
    expect(rows[3].newLine).toBeNull()
    expect(rows[4].newLine).toBe(1)
    expect(rows[5].newLine).toBeNull() // removed
    expect(rows[6].newLine).toBe(2)
    expect(rows[7].newLine).toBe(3)
    expect(rows[8].newLine).toBe(4)
  })

  test('continues numbering across hunks', () => {
    const diff = ['@@ -10,2 +20,2 @@', ' a', ' b', '@@ -50,1 +60,1 @@', ' c'].join('\n')
    const rows = mapDiffLines(diff)
    expect(rows[1].newLine).toBe(20)
    expect(rows[2].newLine).toBe(21)
    expect(rows[4].newLine).toBe(60)
  })
})

describe('steerPrompt', () => {
  test('escapes filename control characters before sending a line', () => {
    expect(steerPrompt('first\nsecond\x1b.rs', 2, '')).toBe('first\\u000asecond\\u001b.rs:2')
  })
  test('formats path:line and comment', () => {
    expect(steerPrompt('src/main.rs', 42, '  use a Vec here  ')).toBe('src/main.rs:42 — use a Vec here')
    expect(steerPrompt('src/main.rs', 42, '')).toBe('src/main.rs:42')
  })
})
