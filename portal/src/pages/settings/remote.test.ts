import { flushPromises } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { openDialogs } from '@/lib/ask'
import { session } from '@/lib/session'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Remote from './remote.vue'

const kvm = {
  enabled: true, available: true, adapter: 'bridge', adapters: [{ id: 'gadget', label: 'Own USB port' }, { id: 'bridge', label: 'Bridge', serial: true, default_baud: 115200 }, { id: 'ch9329', label: 'CH9329', serial: true, default_baud: 9600 }],
  ports: ['/dev/serial0', '/dev/ttyACM0'], board_usb_ports: ['/dev/ttyACM0'], serial_port: '/dev/serial0', bauds: [9600, 115200], serial_baud: 115200,
  layouts: [{ id: 'us', name: 'US' }, { id: 'de', name: 'German', missing: 'ñ' }], layout: 'us', mouse_mode: 'absolute', usb_speed: 'full', usb_power: 'self', jiggle_secs: 0,
}
const power = {
  can_edit: true, state: 'on', led_line: 4, led_chip: 'gpiochip0', button_chip: 'gpiochip0', button_line: 17, reset_chip: 'gpiochip0', reset_line: null, press_ms: 500, long_ms: 5000,
  actions: [{ id: 'wake', label: 'Wake', available: true }, { id: 'force', label: 'Force off', disruptive: true, available: true }],
  board_defaults: { board: 'Test board', button: { chip: 'pins', line: 5, pin: 'pin 29' }, serial: { uart: 'UART0', pins: 'pins 8 and 10' } },
}
const lines = Array.from({ length: 6 }, (_, line) => ({ line, name: `GPIO${line}`, used: line === 4, consumer: 'fan' }))
const answers = () => ({
  'GET /api/kvm': kvm, 'POST /api/kvm': {}, 'GET /api/power': power, 'POST /api/power': {}, 'POST /api/power/action': { message: 'Pressed' }, 'GET /api/power/gpio': { chips: [{ chip: 'gpiochip0', label: 'pins', lines }] },
  'GET /api/capabilities': {}, 'GET /api/console': { enabled: false, port: '', ports: [], bauds: [9600, 115200], baud: 115200 }, 'POST /api/console': {},
  'GET /api/kvm/macros': { can_edit: true, macros: [{ name: 'login', script: 'type admin' }] }, 'POST /api/kvm/macros': {},
  'GET /api/kvm/media': { available: true, enabled: true, dir: '/data', free_bytes: 5e9, cdrom_max_bytes: 1000, images: [{ name: 'big.iso', size: 2000 }, { name: 'a.img', size: 10 }], inserted: { name: 'a.img', cdrom: false, read_only: true } },
})
const ALL = ['settings.view', 'security.manage', 'power.control', 'kvm.media', 'kvm.control', 'console.use']
let box: ReturnType<typeof fakeBox>
beforeEach(() => { box = fakeBox(answers(), ALL) })
const bodies = (what: string) => box.sent.filter((s) => s.what === what).map((s) => s.body)

describe('keyboard and mouse', () => {
  it('does not ask for the macros of a person who cannot use them', async () => {
    box = fakeBox(answers(), ['settings.view'])
    const w = await openPage(Remote)
    expect(w.find('#kvm-adapter').exists()).toBe(true)
    expect(box.sent.map((s) => s.what)).not.toContain('GET /api/kvm/macros')
  })
  it('shows only the settings of the selected adapter, and brings its usual speed', async () => {
    const w = await openPage(Remote)
    expect(w.find('#kvm-serial_port').exists()).toBe(true)
    expect(w.find('#kvm-usb_speed').exists()).toBe(false)
    await w.get('#kvm-adapter').setValue('ch9329')
    expect((w.get('#kvm-serial_baud').element as HTMLSelectElement).value).toBe('9600')
    await w.get('#kvm-adapter').setValue('gadget')
    expect(w.find('#kvm-serial_port').exists()).toBe(false)
    expect(w.find('#kvm-usb_speed').exists()).toBe(true)
  })
  it('warns about the USB port of the bridge board', async () => {
    const w = await openPage(Remote)
    expect(w.find('#kvm-port-warning').exists()).toBe(false)
    await w.get('#kvm-serial_port').setValue('/dev/ttyACM0')
    expect(w.get('#kvm-port-warning').text()).toContain('Select /dev/serial0.')
  })
  it('shows an adapter that is wired one way as a note and not as a warning', async () => {
    box.answers['GET /api/kvm'] = { ...kvm, unconfirmed: true, note: 'not confirmed', adapter_info: { ok: false, silent: true, note: 'No answer <b>.' } }
    let w = await openPage(Remote)
    expect(w.get('#kvm-card-status').text()).toContain('not confirmed')
    expect(w.find('#kvm-card-status .chip.warn, #kvm-card-status .chip.err').exists()).toBe(false)
    expect(w.text()).toContain('No answer <b>.')
    w.unmount()
    box.answers['GET /api/kvm'] = { ...kvm, note: 'port broken', adapter_info: { ok: false, error: 'port broken' } }
    w = await openPage(Remote)
    expect(w.find('#kvm-card .chip.warn, #kvm-card-status .chip.warn').exists()).toBe(true)
  })
  it('sends an empty number as null, so that the box uses its own value', async () => {
    const w = await openPage(Remote)
    await w.get('#kvm-jiggle_secs').setValue('')
    await w.get('#kvm-form').trigger('submit')
    await flushPromises()
    expect(bodies('POST /api/kvm')[0]).toMatchObject({ jiggle_secs: null, rel_scale: null, serial_baud: 115200, adapter: 'bridge' })
  })
  it('changes the current with the power supply, but keeps a typed value', async () => {
    const w = await openPage(Remote)
    await w.get('#kvm-adapter').setValue('gadget')
    await w.get('#kvm-usb_power').setValue('bus')
    expect((w.get('#kvm-usb_ma').element as HTMLInputElement).value).toBe('500')
    await w.get('#kvm-usb_ma').setValue(250)
    await w.get('#kvm-usb_power').setValue('self')
    expect((w.get('#kvm-usb_ma').element as HTMLInputElement).value).toBe('250')
  })
  it('asks again while the adapter is busy, without a change of the form', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      box.answers['GET /api/kvm'] = { ...kvm, adapter_info: { busy: true, error: 'busy' } }
      const w = await openPage(Remote)
      await w.get('#kvm-layout').setValue('de')
      box.answers['GET /api/kvm'] = { ...kvm, adapter_info: { ok: true, description: 'Bridge 1.2', usb_connected: true } }
      await vi.advanceTimersByTimeAsync(2100)
      expect(w.get('#kvm-test-result').text()).toContain('Bridge 1.2')
      expect((w.get('#kvm-layout').element as HTMLSelectElement).value).toBe('de')
      expect(w.get('#kvm-layout-note').text()).toContain('no key for: ñ')
    } finally { vi.useRealTimers() }
  })
  it('offers new firmware for a Pico only after its answer, and installs it after a yes', async () => {
    const fw = { packaged: '1.7.1', busy: false, percent: null, asked: false, pico: null as any }
    box.answers['GET /api/kvm'] = { ...kvm, firmware: fw }
    let w = await openPage(Remote)
    expect(w.get('#kvm-firmware').text()).toContain('No answer yet')
    expect(w.find('#kvm-fw-update, #kvm-fw-drive').exists()).toBe(false)
    w.unmount()
    box.answers['GET /api/kvm'] = { ...kvm, firmware: { ...fw, asked: true, pico: { version: '1.7.0', current: false, note: 'The Pico has firmware 1.7.0.' } } }
    box.answers['POST /api/kvm/firmware'] = { note: 'The Pico now runs firmware 1.7.1.' }
    w = await openPage(Remote)
    await w.get('#kvm-fw-update').trigger('click')
    await answerConfirm(false)
    expect(bodies('POST /api/kvm/firmware')).toEqual([])
    await w.get('#kvm-fw-update').trigger('click')
    await answerConfirm(true)
    await flushPromises()
    expect(bodies('POST /api/kvm/firmware')).toEqual([{ action: 'update' }])
    // Another adapter in the form, not saved yet: nothing about a Pico.
    await w.get('#kvm-adapter').setValue('ch9329')
    expect(w.find('#kvm-firmware, #kvm-speed').exists()).toBe(false)
  })
  it('blocks the update while somebody has control', async () => {
    box.answers['GET /api/kvm'] = { ...kvm, controller: { user: 'ann', since_s: 5 }, firmware: { packaged: '1.7.1', pico: { version: '1.7.0', current: false, note: 'old' } } }
    const w = await openPage(Remote)
    expect(w.get('#kvm-fw-update').attributes('disabled')).toBeDefined()
    expect(w.get('#kvm-fw-drive').attributes('disabled')).toBeDefined()
  })
  it('sets the speed of a CH9329, and sends the kind of source', async () => {
    box.answers['GET /api/kvm'] = { ...kvm, adapter: 'ch9329', serial_baud: 9600, usb_layout: 'computer', split_clicks: true }
    box.answers['POST /api/kvm/speed'] = { note: 'done' }
    const w = await openPage(Remote)
    await w.get('#kvm-speed-set').trigger('click')
    await answerConfirm(true)
    await flushPromises()
    expect(bodies('POST /api/kvm/speed')).toEqual([{ baud: 115200 }])
    await w.get('#kvm-form').trigger('submit')
    await flushPromises()
    expect(bodies('POST /api/kvm')[0]).toMatchObject({ usb_layout: 'computer', split_clicks: true })
  })
  it('hides the macro editor from an account that cannot change macros', async () => {
    box.answers['GET /api/kvm/macros'] = { can_edit: false, macros: [] }
    expect((await openPage(Remote)).find('#kvm-macros').exists()).toBe(false)
  })
  it('opens a saved macro and keeps it selected after a save', async () => {
    const w = await openPage(Remote)
    await w.get('#kvm-macro-pick').setValue('login')
    expect((w.get('#macro-script').element as HTMLTextAreaElement).value).toBe('type admin')
    await w.get('#kvm-macro-form').trigger('submit')
    await flushPromises()
    expect(bodies('POST /api/kvm/macros')).toEqual([{ name: 'login', script: 'type admin' }])
    expect((w.get('#kvm-macro-pick').element as HTMLSelectElement).value).toBe('login')
  })
})

describe('power', () => {
  it('asks before it cuts the source off, and not before a wake', async () => {
    const w = await openPage(Remote)
    const [wake, force] = w.findAll('#power-actions button')
    await force!.trigger('click')
    await answerConfirm(false)
    expect(bodies('POST /api/power/action')).toEqual([])
    await wake!.trigger('click')
    await flushPromises()
    expect(bodies('POST /api/power/action')).toEqual([{ action: 'wake' }])
  })
  it('opens without a question, and reads the lines after the unlock', async () => {
    let unlocked = false
    box.answers['GET /api/power/gpio'] = () => (unlocked ? { chips: [{ chip: 'gpiochip0', label: 'pins', lines }] } : new Response(JSON.stringify({ code: 'elevation_required', error: 'locked' }), { status: 403 }))
    const w = await openPage(Remote)
    expect(openDialogs.value).toHaveLength(0)
    expect(w.text()).not.toContain('in use by fan')
    unlocked = true
    session.elevatedUntil = Date.now() + 60_000
    await flushPromises()
    expect(w.text()).toContain('in use by fan')
  })
  it('says which line is free, in use or missing', async () => {
    const w = await openPage(Remote)
    expect(w.get('#pw-hint-led').text()).toContain('is in use by fan')
    expect(w.get('#pw-hint-button').text()).toContain('has no line 17')
    await w.get('[name=button_line]').setValue(5)
    expect(w.get('#pw-hint-button').text()).toBe('line 5: GPIO5, free')
  })
  it('fills in the suggested pins, and saves an empty line as not wired', async () => {
    const w = await openPage(Remote)
    await w.get('#pw-use-defaults').trigger('click')
    await w.get('#power-form').trigger('submit')
    await flushPromises()
    expect(bodies('POST /api/power')[0]).toMatchObject({ button_chip: 'pins', button_line: 5, reset_line: null, led_line: 4 })
    expect(w.get('#kvm-board-serial').text()).toContain('UART0, pins 8 and 10')
  })
  it('hides the wiring from an account that can only press the buttons', async () => {
    box.answers['GET /api/power'] = { ...power, can_edit: false }
    const w = await openPage(Remote)
    expect(w.find('#power-form').exists()).toBe(false)
    expect(w.findAll('#power-actions button')).toHaveLength(2)
  })
})

describe('virtual media and console', () => {
  it('blocks a large ISO as a CD-ROM and the delete of the inserted image', async () => {
    const w = await openPage(Remote)
    const [big, img] = w.findAll('#media-images tbody tr')
    expect(big!.findAll('button').map((b) => (b.element as HTMLButtonElement).disabled)).toEqual([true, false, false, false])
    expect(img!.findAll('button').at(-1)!.attributes('disabled')).toBeDefined()
  })
  it('asks before the serial console goes on', async () => {
    const w = await openPage(Remote)
    await w.get('#con-on').setValue(true)
    await w.get('#con-port').setValue(' /dev/ttyUSB0 ')
    await w.get('#con-form').trigger('submit')
    await answerConfirm(true)
    expect(bodies('POST /api/console')).toEqual([{ enabled: true, port: '/dev/ttyUSB0', baud: 115200 }])
  })
})
