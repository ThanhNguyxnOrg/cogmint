/** Month-to-date spend and the honest projection at the current daily pace. */
export interface BudgetPace {
  monthCost: number
  dayOfMonth: number
  daysInMonth: number
  projected: number
  monthPct: number
  projectedPct: number
}

export function budgetPace(
  monthCost: number,
  dayOfMonth: number,
  daysInMonth: number,
  monthlyCap: number,
): BudgetPace {
  const d = Math.max(1, Math.min(daysInMonth, dayOfMonth))
  const projected = (monthCost / d) * daysInMonth
  return {
    monthCost,
    dayOfMonth: d,
    daysInMonth,
    projected,
    monthPct: monthlyCap > 0 ? Math.min(100, (monthCost / monthlyCap) * 100) : 0,
    projectedPct: monthlyCap > 0 ? Math.min(200, (projected / monthlyCap) * 100) : 0,
  }
}
