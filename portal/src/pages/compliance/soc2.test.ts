import { type VueWrapper, flushPromises } from '@vue/test-utils'
import { afterEach, describe, expect, it } from 'vitest'
import { byCriterion } from '@/lib/soc2'
import { fakeBox, openPage } from '@/test/box'
import Soc2 from './soc2.vue'

const check = (id: string, status: string, criteria: string, more = {}) => ({ id, status, title: `Check ${id}`, criteria, ...more })
const checks = [check('a', 'pass', 'CC6.1'), check('b', 'warn', 'CC6.1, CC6.3', { link: 'settings/network' }), check('c', 'fail', 'A1.2'), check('d', 'later', 'CC7.2')]
const row = { id: 9, ts: 1_700_000_000_000, actor: 'ann', action: 'viewer.details', target: '#1 of bob', result: 'refused: no' }
const answers = () => ({ 'GET /api/compliance': { note: 'Evidence, not a certification.', checks, summary: {} }, 'GET /api/audit/verify': { ok: true, rows: 120 }, 'GET /api/audit?limit=8': [row] })
let w: VueWrapper
afterEach(() => w?.unmount())

describe('checks by criterion', () => {
  it('counts a check for each of its criteria, CC before A', () => {
    const k = byCriterion(checks)
    expect(k.map((x) => [x.code, x.counts.pass, x.total])).toEqual([['CC6.1', 1, 2], ['CC6.3', 0, 1], ['CC7.2', 0, 1], ['A1.2', 0, 1]])
    expect(k[2]!.counts.unknown, 'a status of a newer box').toBe(1)
    expect(byCriterion([])).toEqual([])
  })
})
describe('the SOC 2 page', () => {
  it('shows the score, the worst first, the criteria and the audit trail', async () => {
    fakeBox(answers(), ['compliance.view', 'audit.view', 'users.view'])
    w = await openPage(Soc2)
    expect(w.get('#s2-score').text()).toContain('25 %')
    expect(w.get('#s2-score').text()).toContain('1 of 4 checks are OK')
    expect(w.findAll('#s2-open li').map((x) => x.text().match(/Check [a-d]/)![0])).toEqual(['Check c', 'Check b', 'Check d'])
    expect(w.get('#s2-open li:nth-child(2) a').attributes('href')).toBe('/settings/network')
    expect(w.findAll('.s2-criterion')).toHaveLength(4)
    await w.get('.s2-criterion button').trigger('click')
    expect(w.get('.s2-criterion ul').text()).toContain('Check b')
    expect(w.get('#s2-chain').text()).toBe('Audit trail intact')
    expect(w.get('#s2-recent').text()).toContain('viewer.details')
  })
  it('says that the audit trail is broken', async () => {
    fakeBox({ ...answers(), 'GET /api/audit/verify': { ok: false, rows: 120, first_bad_id: 7 } }, ['compliance.view', 'audit.view'])
    w = await openPage(Soc2)
    expect(w.get('#s2-chain').classes()).toContain('err')
    expect(w.get('#s2-chain').text()).toContain('#7')
  })
  it('asks only for what the account may see', async () => {
    const { sent } = fakeBox(answers(), ['compliance.view'])
    w = await openPage(Soc2)
    expect(sent.map((s) => s.what)).toEqual(['GET /api/compliance'])
    for (const id of ['#s2-recent', '#s2-audit', '#s2-review']) expect(w.find(id).exists()).toBe(false)
  })
  it('asks for the code before the access review', async () => {
    const { sent } = fakeBox({ ...answers(), 'GET /api/session': { elevated_minutes: 20 } }, ['compliance.view', 'audit.view', 'users.view'])
    w = await openPage(Soc2)
    await w.get('#s2-review').trigger('click')
    await flushPromises()
    expect(sent.at(-1)!.what).toBe('GET /api/session') // the dialog for the code opens, no download
  })
  it('shows an error instead of an empty score', async () => {
    fakeBox({}, ['compliance.view'])
    w = await openPage(Soc2)
    expect(w.get('#s2-state').text()).toContain('Could not load the checks')
  })
})
