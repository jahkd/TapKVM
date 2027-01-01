import { flushPromises } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import { openDialogs } from '@/lib/ask'
import { session } from '@/lib/session'
import Video from '@/pages/settings/video.vue'
import AccountCard from './AccountCard.vue'
import EncryptionCard from './EncryptionCard.vue'
import HomeAssistantCard from './HomeAssistantCard.vue'
import StorageCard from './StorageCard.vue'

const EACH = ['settings.view', 'settings.manage', 'security.manage', 'system.manage', 'dashboard.view']
const bodies = (box: ReturnType<typeof fakeBox>, what: string) => box.sent.filter((s) => s.what === what).map((s) => s.body)
const input = (w: Awaited<ReturnType<typeof openPage>>, id: string) => w.get(`#${id}`).element as HTMLInputElement

describe('storage', () => {
  const values = { flush_minutes: 15, security_flush_seconds: 5, journal_on_sd: false, journal_sync_minutes: 60, journal_max_mb: 50 }
  const store = { auto: true, settings: values, manual: { ...values, flush_minutes: 7 }, recommended: { ...values, flush_minutes: 30 }, defaults: { ...values, flush_minutes: 10 }, hardware_summary: 'an SD card', reasons: ['spare the card'], db_bytes: 2e6, estimate: { db_saves_per_day: 48, db_mb_per_day: 96, journal_syncs_per_day: 0 }, limits: { flush_minutes: [1, 60] } }
  const answers = { 'GET /api/storage': store, 'POST /api/storage': {} }
  it('shows the recommended values with Automatic, and the own values without it', async () => {
    const box = fakeBox(answers, EACH)
    const w = await openPage(StorageCard)
    expect(input(w, 'st-flush').value).toBe('30')
    expect((w.get('#st-manual').element as HTMLFieldSetElement).disabled).toBe(true)
    await w.get('#st-auto').setValue(false)
    expect(input(w, 'st-flush').value).toBe('7')
    await w.get('#st-form').trigger('submit')
    await flushPromises()
    expect(bodies(box, 'POST /api/storage')).toEqual([{ ...values, auto: false, flush_minutes: 7 }])
    w.unmount()
  })
  it('does not send a change of the system log without the permission for it', async () => {
    const box = fakeBox({ ...answers, 'GET /api/storage': { ...store, auto: false } }, ['settings.view', 'settings.manage'])
    const w = await openPage(StorageCard)
    await w.get('#st-journal').setValue(true)
    await w.get('#st-form').trigger('submit')
    await flushPromises()
    expect(bodies(box, 'POST /api/storage')).toEqual([])
    w.unmount()
  })
})

describe('stream encryption', () => {
  const answers = { 'GET /api/tls/ciphers': { order: 'auto', active: 'AES', aes_hardware: true }, 'GET /api/stream/plain': { enabled: false, port: 8444 }, 'GET /api/ha': { rtsp_port: 8554 }, 'POST /api/tls/ciphers': {}, 'POST /api/stream/plain': {} }
  it('sends only what changed', async () => {
    const box = fakeBox(answers, EACH)
    const w = await openPage(EncryptionCard)
    await w.get('#enc-order').setValue('chacha')
    await w.get('#enc-form').trigger('submit')
    await flushPromises()
    expect(bodies(box, 'POST /api/tls/ciphers')).toEqual([{ order: 'chacha' }])
    expect(bodies(box, 'POST /api/stream/plain')).toEqual([])
    w.unmount()
  })
  it('asks before it sends video unencrypted, and does nothing after a no', async () => {
    const box = fakeBox(answers, EACH)
    const w = await openPage(EncryptionCard)
    await w.get('#enc-plain').setValue(true)
    await w.get('#enc-form').trigger('submit')
    await answerConfirm(false)
    expect(bodies(box, 'POST /api/stream/plain')).toEqual([])
    await w.get('#enc-form').trigger('submit')
    await answerConfirm(true)
    expect(bodies(box, 'POST /api/stream/plain')).toEqual([{ enabled: true, port: 8444 }])
    w.unmount()
  })
})

describe('a port of two listeners', () => {
  it('is refused under the field, before anything is sent', async () => {
    const box = fakeBox({ 'GET /api/tls/ciphers': { order: 'auto' }, 'GET /api/stream/plain': { enabled: true, port: 8444 }, 'GET /api/ha': { rtsp_port: 8554 }, 'POST /api/stream/plain': {} }, EACH)
    const w = await openPage(EncryptionCard)
    await w.get('#enc-port').setValue('8554')
    await w.get('#enc-form').trigger('submit')
    await flushPromises()
    expect(w.get('#enc-form').text()).toContain('8554')
    expect(bodies(box, 'POST /api/stream/plain')).toEqual([])
    w.unmount()
  })
})

describe('Home Assistant', () => {
  const ha = { rtsp_enabled: false, rtsp_port: 8554, rtsp_allow_public: false, rtsp_url: 'rtsp://box/live', rtsp_status: {}, mqtt_status: {}, mqtt_enabled: true, mqtt_host: 'ha.local', mqtt_port: 1883, mqtt_user: 'u', mqtt_prefix: 'homeassistant', allow_control: false, mqtt_password_set: true, logins: [{ id: 4, label: 'HA', username: 'ha-1', created: 1, last_used: 1, last_ip: '192.0.2.4' }] }
  it('never sends a saved password again, and sends a new one', async () => {
    const box = fakeBox({ 'GET /api/ha': ha, 'POST /api/ha': {} }, EACH)
    const w = await openPage(HomeAssistantCard)
    await w.get('#ha-mqtt-form').trigger('submit')
    await flushPromises()
    expect(bodies(box, 'POST /api/ha')[0]).toEqual({ mqtt_enabled: true, mqtt_host: 'ha.local', mqtt_port: '1883', mqtt_user: 'u', mqtt_prefix: 'homeassistant', allow_control: false })
    await w.get('[name=mqtt_password]').setValue('new one')
    await w.get('#ha-mqtt-form').trigger('submit')
    await flushPromises()
    expect(bodies(box, 'POST /api/ha')[1]).toMatchObject({ mqtt_password: 'new one' })
    w.unmount()
  })
  it('revokes a login only after a yes', async () => {
    const box = fakeBox({ 'GET /api/ha': ha, 'DELETE /api/ha/logins/4': { streams_ended: 1 } }, EACH)
    const w = await openPage(HomeAssistantCard)
    await w.get('#ha-logins .btn').trigger('click')
    await answerConfirm(false)
    expect(bodies(box, 'DELETE /api/ha/logins/4')).toHaveLength(0)
    await w.get('#ha-logins .btn').trigger('click')
    await answerConfirm(true)
    expect(bodies(box, 'DELETE /api/ha/logins/4')).toHaveLength(1)
    w.unmount()
  })
})

describe('video', () => {
  const settings = { quality_auto: true, pinned_level: 0, budget_kbps: 16000, max_viewers: 6, board_limit: { max_bitrate_kbps: 8000, lifted: false }, max_mode: 'auto', second_stream: 'auto', encoder_mode: 'auto', encoders: [], edid_profile: '1080p60', edid_color: 'auto', edid_choices: [{ value: '1080p60', label: '1080p 60' }, { value: '720p60', label: '720p 60' }], edid_fallback: '', audio_enabled: true }
  it('sends the quality as numbers and saves each card on its own', async () => {
    const box = fakeBox({ 'GET /api/settings': settings, 'GET /api/capabilities': {}, 'POST /api/settings': {} }, EACH)
    const w = await openPage(Video)
    expect(w.get('#q-beyond-row').text()).toContain('at most 8000 kbit/s')
    expect((w.get('#q-viewers').element as HTMLInputElement).value).toBe('6')
    await w.get('#q-budget').setValue('9000')
    await w.get('#q-viewers').setValue('12')
    await w.get('#q-form').trigger('submit')
    await flushPromises()
    expect(bodies(box, 'POST /api/settings')[0]).toMatchObject({ quality_auto: true, budget_kbps: 9000, max_viewers: 12, beyond_board_limit: false })
    expect(bodies(box, 'POST /api/settings')[0]).not.toHaveProperty('edid_profile')
    await w.get('#edid-profile').setValue('720p60')
    await w.get('#edid-form').trigger('submit')
    await flushPromises()
    expect(bodies(box, 'POST /api/settings')[1]).toEqual({ edid_profile: '720p60', edid_color: 'auto', edid_force: false })
    w.unmount()
  })
  it('shows the modes of a capture card in place of the HDMI input mode', async () => {
    fakeBox({ 'GET /api/settings': { ...settings, card: { mode: 'auto', modes: [] } }, 'GET /api/capabilities': {} }, EACH)
    const w = await openPage(Video)
    expect(w.find('#card-mode-card').exists()).toBe(true)
    expect(w.find('#edid-card').exists()).toBe(false)
    w.unmount()
  })
})

describe('own account', () => {
  it('offers the set-up without an authenticator, and the recovery codes with one', async () => {
    fakeBox({ 'GET /api/session': { totp_enabled: false } }, [])
    let w = await openPage(AccountCard)
    expect(w.find('#totp-setup').exists()).toBe(true)
    expect(w.find('#totp-codes').exists()).toBe(false)
    w.unmount()
    fakeBox({ 'GET /api/session': { totp_enabled: true, recovery_codes_left: 3 } }, [])
    w = await openPage(AccountCard)
    expect(w.find('#totp-setup').exists()).toBe(false)
    expect(w.get('#sec-kv').text()).toContain('3')
    w.unmount()
  })
  it('makes new recovery codes only after a yes, and shows them', async () => {
    const box = fakeBox({ 'GET /api/session': { totp_enabled: true, recovery_codes_left: 1 }, 'POST /api/me/totp/recovery-codes': { recovery_codes: ['aaaa-bbbb'] } }, [])
    session.elevatedUntil = Date.now() + 1e6
    const w = await openPage(AccountCard)
    await w.get('#totp-codes').trigger('click')
    await answerConfirm(false)
    expect(bodies(box, 'POST /api/me/totp/recovery-codes')).toHaveLength(0)
    await w.get('#totp-codes').trigger('click')
    await answerConfirm(true)
    expect(bodies(box, 'POST /api/me/totp/recovery-codes')).toHaveLength(1)
    expect(JSON.stringify(openDialogs.value[0]?.props)).toContain('aaaa-bbbb')
    w.unmount()
  })
})
