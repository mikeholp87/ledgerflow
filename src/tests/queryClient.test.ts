import { MutationObserver } from '@tanstack/react-query'
import { describe, expect, it } from 'vitest'
import { createQueryClient } from '@/lib/queryClient'

describe('app query cache', () => {
  it('marks every cached query stale after any successful mutation (no report can show pre-change numbers)', async () => {
    const qc = createQueryClient()
    qc.setQueryData(['biz-pnl', '2026-01-01', '2026-12-31'], { net: 1 })
    qc.setQueryData(['dashboard'], { net: 2 })
    expect(qc.getQueryState(['biz-pnl', '2026-01-01', '2026-12-31'])?.isInvalidated).toBe(false)
    await new MutationObserver(qc, { mutationFn: async () => 'ok' }).mutate()
    expect(qc.getQueryState(['biz-pnl', '2026-01-01', '2026-12-31'])?.isInvalidated).toBe(true)
    expect(qc.getQueryState(['dashboard'])?.isInvalidated).toBe(true)
  })
  it('does not invalidate anything when the mutation fails', async () => {
    const qc = createQueryClient()
    qc.setQueryData(['dashboard'], { net: 2 })
    await new MutationObserver(qc, { mutationFn: async () => { throw new Error('nope') } }).mutate().catch(() => undefined)
    expect(qc.getQueryState(['dashboard'])?.isInvalidated).toBe(false)
  })
})
