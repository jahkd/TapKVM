import { type VueWrapper, flushPromises } from '@vue/test-utils'
import { afterEach, expect, it } from 'vitest'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Checks from './checks.vue'
import Fail2ban from './fail2ban.vue'

const check = (id: string, status: string, more = {}) => ({ id, status, title: id, criteria: 'CC6', detail: '', advice: `do ${id}`, ...more })
const answers = () => ({
  'GET /api/compliance': { note: '', summary: { pass: 1, fail: 2 }, checks: [check('good', 'pass'), check('sudo', 'fail', { fix: 'sudo_nopasswd_off' }), check('clock', 'fail', { fix: 'ntp_on' }), check('link', 'warn', { link: 'settings/network' })] },
  'POST /api/compliance/fix': {},
  'GET /api/tools': { tools: { fail2ban: { supported: true, installed: true } }, mem_mb: 900 },
  'GET /api/fail2ban': { installed: true, active: true, your_ip: '192.0.2.9', jails: [{ name: 'sshd', failed_now: 0, failed_total: 0, banned_now: 1, banned_total: 1, banned: ['192.0.2.1'] }], limits: { maxretry: 3, ignoreip: ['192.0.2.8'] } },
  'POST /api/fail2ban/settings': {},
})
const all = ['compliance.view', 'compliance.fix', 'security.manage', 'dashboard.view']
let w: VueWrapper
afterEach(() => w.unmount())

it('shows what to fix first, and asks before a fix that changes accounts', async () => {
  const { sent } = fakeBox(answers(), all)
  w = await openPage(Checks)
  expect(w.findAll('.cp-status').map((x) => x.text())).toEqual(['Fix', 'Fix', 'Check', 'OK'])
  expect(w.get('a.btn').attributes('href')).toBe('/settings/network')
  const fixes = () => sent.filter((s) => s.what.startsWith('POST')).map((s) => s.body.id)
  await w.findAll('.btn-primary')[0]!.trigger('click')
  await answerConfirm(false)
  expect(fixes()).toEqual([])
  await w.findAll('.btn-primary')[1]!.trigger('click')
  await flushPromises()
  expect(fixes()).toEqual(['ntp_on'])
})

it('saves the limits of fail2ban with the address of the person', async () => {
  const { sent } = fakeBox(answers(), all)
  w = await openPage(Fail2ban)
  expect(w.get('#f2-chip').text()).toBe('1 banned now')
  await w.get('#f2-mine').trigger('click')
  await w.get('#f2-form').trigger('submit')
  await flushPromises()
  expect(sent.find((s) => s.what === 'POST /api/fail2ban/settings')!.body).toEqual({ maxretry: 3, findtime_min: 10, bantime_min: 60, ignoreip: ['192.0.2.8', '192.0.2.9'] })
})
