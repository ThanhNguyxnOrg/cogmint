import { describe, expect, test } from 'vitest'
import { budgetPace } from './budgetPace'

describe('budgetPace', () => {
  test('projects month-end spend from the running daily average', () => {
    const p = budgetPace(60, 12, 30, 300)
    expect(p.dayOfMonth).toBe(12)
    expect(p.projected).toBeCloseTo(150, 5)
    expect(p.monthPct).toBeCloseTo(20, 5)
    expect(p.projectedPct).toBeCloseTo(50, 5)
  })

  test('reports actual spend and projected percentages over the cap', () => {
    const p = budgetPace(50, 1, 28, 100)
    expect(p.projected).toBeCloseTo(1400, 5)
    expect(p.projectedPct).toBe(1400)
    expect(budgetPace(150, 15, 30, 100).monthPct).toBe(150)
  })

  test('zero cap means no percentage', () => {
    const p = budgetPace(10, 5, 30, 0)
    expect(p.monthPct).toBe(0)
    expect(p.projectedPct).toBe(0)
  })
})
