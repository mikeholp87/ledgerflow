import { describe, expect, it } from 'vitest'
import { decisionsFor } from '@/features/imports/Import'

describe('import review choices', () => {
  it('never offers to force in a line whose institution id is already posted', () => {
    expect(decisionsFor({ status: 'duplicate', external_id: 'FIT-1' })).toEqual(['skip'])
  })
  it('lets an id-less repeat be imported on purpose (two identical coffees can be real)', () => {
    expect(decisionsFor({ status: 'duplicate', external_id: null })).toEqual(['skip', 'import'])
  })
  it('defaults and options for near-matches and transfers', () => {
    expect(decisionsFor({ status: 'possible_duplicate', external_id: 'x' })[0]).toBe('match')
    expect(decisionsFor({ status: 'transfer_candidate', external_id: 'x' })).toContain('transfer')
    expect(decisionsFor({ status: 'wrong_currency', external_id: null })).toEqual(['skip'])
    expect(decisionsFor({ status: 'conflict', external_id: 'x' })).toEqual(['skip'])
  })
})
