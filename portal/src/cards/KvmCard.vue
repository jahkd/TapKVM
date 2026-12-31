<script setup lang="ts">
import { computed, onScopeDispose, reactive, shallowRef, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import MacroEditor from '@/components/MacroEditor.vue'
import PageForm from '@/components/PageForm.vue'
import { BACKGROUND, api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { NUMBER } from '@/lib/field'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { capabilityNote, fmtDur } from '@/lib/pure.js'
import { can } from '@/lib/session'

const { serialPins } = defineProps<{ serialPins?: { uart: string; pins: string; note?: string } }>()
const manage = can('security.manage')
const kvm = useLoad(() => api('/api/kvm'), { perm: 'settings.view' })
const r = kvm.data
/** The state line. It changes on its own when the adapter answers: the form stays as it is. */
const now = shallowRef<any>(null)
const info = shallowRef<any>(null)
const caps = useLoad(() => api('/api/capabilities'), { perm: 'dashboard.view' })
const usbNote = computed(() => capabilityNote(caps.data.value?.usb))

const EMPTY = { enabled: false, adapter: 'gadget', serial_port: '', serial_baud: 0, mouse_mode: 'relative', rel_scale: '' as number | '', layout: 'us', jiggle_secs: '' as number | '', type_delay_ms: '' as number | '', media: false, usb_speed: 'full', usb_power: 'self', usb_ma: '' as number | '', usb_layout: 'device', split_clicks: false }
const form = reactive({ ...EMPTY })

// While the writer is busy, its answer comes later: the card asks again for 30 seconds.
let timer = 0
let gone = false
onScopeDispose(() => { gone = true; clearTimeout(timer) })
function showInfo(i: any, tries = 15) {
  clearTimeout(timer)
  if (gone) return
  info.value = i
  if (!i?.busy || !tries) return
  timer = window.setTimeout(async () => {
    try {
      const v = await api('/api/kvm', BACKGROUND)
      if (!v.adapter_info?.busy) now.value = v
      showInfo(v.adapter_info, tries - 1)
    } catch { showInfo(i, tries - 1) }
  }, 2000)
}
watch(r, (v) => {
  for (const k of Object.keys(EMPTY) as (keyof typeof EMPTY)[]) (form as any)[k] = v[k] ?? EMPTY[k]
  now.value = v
  showInfo(v.adapter_info)
})

const adapter = computed(() => r.value?.adapters?.find((a: any) => a.id === form.adapter))
const serial = computed(() => !!adapter.value?.serial)
const boardUsb = computed<string[]>(() => r.value?.board_usb_ports ?? [])
const ports = computed<string[]>(() => [...new Set<string>([...(r.value?.ports ?? []), r.value?.serial_port])].filter(Boolean))
const pinsPort = computed(() => [serialPins?.uart, '/dev/serial0'].find((p) => p && ports.value.includes(p)))
/** The sketch of the bridge reads its RX pin: the USB port of its own board is the wrong port. */
const portWarning = computed(() => (form.adapter === 'bridge' && boardUsb.value.includes(form.serial_port)
  ? `This is the USB port of an Arduino or a similar board. The bridge sketch reads keys from its RX pin and not from this port. ${pinsPort.value ? `Select ${pinsPort.value}.` : 'Select the serial port of the pins.'}` : ''))
const layoutNote = computed(() => {
  const missing = r.value?.layouts?.find((l: any) => l.id === form.layout)?.missing
  return missing ? ` This layout has no key for: ${[...missing].join(' ')}` : ''
})
const newAdapter = () => { if (serial.value) form.serial_baud = adapter.value.default_baud }
/** Another power supply brings its usual current, unless a person typed a value. */
function newPower() {
  const bus = form.usb_power === 'bus'
  if (form.usb_ma === '' || Number(form.usb_ma) === (bus ? 100 : 500)) form.usb_ma = bus ? 500 : 100
}
const number = (v: number | '') => (v === '' ? null : Number(v))
async function save() {
  const { serial_baud, ...rest } = form
  const x = await post('/api/kvm', { ...rest, rel_scale: number(form.rel_scale), usb_ma: number(form.usb_ma), jiggle_secs: number(form.jiggle_secs), type_delay_ms: number(form.type_delay_ms), ...(serial_baud ? { serial_baud } : {}) })
  if (x.gadget?.error) toast(`Saved, but the keyboard/mouse device could not be set up: ${x.gadget.error}`, true)
  else toast('Remote control settings saved')
  await kvm.load()
}
const testing = shallowRef(false)
const test = guard(async () => {
  testing.value = true
  try {
    showInfo(await post('/api/kvm/test'))
    now.value = await api('/api/kvm')
  } finally { testing.value = false }
})
/** Only for what is saved: the box speaks with the adapter of its settings. */
const saved = computed(() => r.value?.adapter === form.adapter && r.value?.serial_port === form.serial_port)
const firmware = computed(() => now.value?.firmware)
const working = shallowRef('')
const percent = shallowRef<number | null>(null)
async function firmwareJob(action: 'check' | 'update' | 'bootsel') {
  working.value = action
  const poll = action === 'update' ? window.setInterval(async () => { try { percent.value = (await api('/api/kvm', BACKGROUND)).firmware?.percent ?? percent.value } catch { /* the next one */ } }, 1000) : 0
  try { toast((await post('/api/kvm/firmware', { action })).note) } finally {
    clearInterval(poll)
    working.value = ''
    percent.value = null
    now.value = await api('/api/kvm')
  }
}
const check = guard(() => firmwareJob('check'))
const update = guard(async () => {
  if (await confirmDialog(`TapKVM sends firmware ${firmware.value?.packaged} over the serial wires. The keyboard and mouse stop for about half a minute. The Pico stays plugged into the source, and keeps its old firmware if something goes wrong.`, { title: 'Update the Pico?', action: 'Update' })) await firmwareJob('update')
})
const drive = guard(async () => {
  if (await confirmDialog('Do this only to copy a .uf2 file by hand. First plug the USB cable of the Pico into a USB port of this TapKVM board. The serial wires stay connected. A Pico in the source stays as it is.', { title: 'Open the USB drive of the Pico?', action: 'Open the drive' })) await firmwareJob('bootsel')
})
const newSpeed = shallowRef(115200)
const setSpeed = guard(async () => {
  if (!await confirmDialog('The module stores this speed. It needs the wire from its TX pin to this board. At 115200 baud, use short wires.', { title: `Set the module to ${newSpeed.value} baud?`, action: 'Set the speed' })) return
  toast((await post('/api/kvm/speed', { baud: newSpeed.value })).note)
  await kvm.load()
})
const end = guard(async () => {
  toast((await post('/api/kvm/release')).released ? 'Control session ended' : 'Nobody was controlling')
  await kvm.load()
})
</script>

<template>
  <div id="kvm-card" class="card wide" data-section="keyboard">
    <div class="row">
      <h2 class="!m-0">Remote control (keyboard/mouse)</h2><span class="flex-1" />
      <span v-if="now" id="kvm-card-status" class="small"><span v-if="!now.enabled" class="muted">off</span><span v-else-if="!now.available" class="chip err">{{ now.note || 'not available' }}</span><template v-else><span class="chip ok">ready</span> <span v-if="now.note" class="chip" :class="{ warn: !now.unconfirmed }">{{ now.note }}</span><template v-if="now.controller"> · {{ now.controller.user }} is controlling ({{ fmtDur(now.controller.since_s) }})</template></template></span>
    </div>
    <p v-if="kvm.state.value === 'failed'" class="muted">{{ kvm.error.value }}</p>
    <p v-if="now?.enabled && now.help" id="kvm-help" class="small muted">{{ now.help }}</p>
    <p v-if="usbNote && !serial" class="banner warn">{{ usbNote }}</p>
    <HintText>This board's USB <b>device</b> (OTG) port, where it has one, acts as a keyboard and mouse for the HDMI source (e.g. plugged into your DVR's USB port).<template #more>Admins can then click and type on the <b>Live preview</b>. One person controls at a time. Every control session is in the audit trail.</template></HintText>
    <PageForm id="kvm-form" class="grid gap-x-4 @xl:grid-cols-2" :submit="save">
      <label class="check @xl:col-span-2"><input v-model="form.enabled" type="checkbox" name="enabled"> Enable remote keyboard/mouse</label>
      <div class="@xl:col-span-2">
        <label for="kvm-adapter" class="label">What plays keyboard and mouse</label><select id="kvm-adapter" v-model="form.adapter" class="field w-full" name="adapter" @change="newAdapter"><option v-for="a in r?.adapters" :key="a.id" :value="a.id">{{ a.label }}</option></select>
        <HintText>Boards without a USB device port use an external adapter between the source's USB port and this board.<template #more>Most single-board computers and PCs can only host USB devices. The adapter plugs into the source's USB port and into this board's serial pins or a USB port. Wiring: docs/WIRING.md and docs/HARDWARE.md.</template></HintText>
        <p v-if="r?.adapter_advice && (serial || r.adapter_needed)" id="kvm-adapter-advice" class="small mt-1">{{ r.adapter_advice }}</p>
        <p v-if="serialPins" id="kvm-board-serial" class="small mt-1">This board's header serial port: {{ serialPins.uart }}, {{ serialPins.pins }}{{ serialPins.note ? ` (${serialPins.note})` : '' }}.</p>
      </div>
      <template v-if="serial">
        <div><label for="kvm-serial_port" class="label">Adapter's serial port</label><select id="kvm-serial_port" v-model="form.serial_port" class="field w-full" name="serial_port"><option value="">{{ ports.length ? 'Choose a port' : 'No serial port found: plug the adapter in' }}</option><option v-for="p in ports" :key="p" :value="p">{{ p }}{{ boardUsb.includes(p) ? ' (USB port of an Arduino or similar)' : '' }}</option></select><p v-if="portWarning" id="kvm-port-warning" class="small mt-1">{{ portWarning }}</p></div>
        <div><label for="kvm-serial_baud" class="label">Serial speed</label><select id="kvm-serial_baud" v-model="form.serial_baud" class="field w-full" name="serial_baud"><option v-for="b in r?.bauds" :key="b" :value="b">{{ b }}</option></select></div>
        <div class="row @xl:col-span-2"><button v-if="manage" id="kvm-test" class="btn btn-sm" type="button" :disabled="testing" @click="test">Test the adapter</button><span id="kvm-test-result" class="small" role="status"><span v-if="testing" class="muted">asking the adapter…</span><template v-else-if="info?.ok"><span class="chip ok">{{ info.description }}</span> <span class="chip" :class="info.usb_connected ? 'ok' : 'warn'">{{ info.usb_connected ? 'the source has recognised it' : 'not recognised by the source yet (its USB cable?)' }}</span></template><span v-else-if="info?.silent" class="muted">{{ info.note }}</span><span v-else-if="info" class="chip warn">{{ info.error || 'no answer' }}</span></span></div>
      </template>
      <div v-if="serial && form.adapter === 'bridge' && saved" id="kvm-firmware" class="@xl:col-span-2">
        <div class="row">
          <b class="small">Firmware of the Pico</b>
          <span class="small" role="status"><span v-if="working || firmware?.busy" class="muted">{{ working === 'update' || firmware?.percent != null ? `updating… ${percent ?? firmware?.percent ?? 0} %` : 'asking the Pico…' }}</span><span v-else-if="firmware?.pico" class="chip" :class="firmware.pico.current ? 'ok' : 'warn'">{{ firmware.pico.note }}</span><span v-else class="muted">{{ firmware?.asked ? 'This adapter does not say its version. A Pico says it from firmware 1.7.1 on.' : 'No answer yet. The version needs the wire from the Pico to this board.' }}</span></span>
          <template v-if="manage"><button id="kvm-fw-check" class="btn btn-sm" type="button" :disabled="!!working" @click="check">Check</button><button v-if="firmware?.pico && !firmware.pico.current" id="kvm-fw-update" class="btn btn-sm btn-primary" type="button" :disabled="!!working || !!now?.controller" @click="update">Update to {{ firmware.packaged }}</button><button v-if="firmware?.pico" id="kvm-fw-drive" class="btn btn-sm" type="button" :disabled="!!working || !!now?.controller" @click="drive">Open its USB drive</button></template>
        </div>
        <HintText>For a Raspberry Pi Pico, Pico W, Pico 2 or Pico 2 W. An update goes over the serial wires.<template #more>The Pico takes only firmware that the TapKVM project signed, and never an older version. The source cannot change it over USB. The first install of 1.7.1 needs the BOOTSEL button one time: docs/WIRING.md.</template></HintText>
      </div>
      <div v-if="form.adapter === 'ch9329' && saved && manage" id="kvm-speed" class="row @xl:col-span-2"><span class="small">A faster line makes the mouse smoother.</span><label for="kvm-new-speed" class="small">New speed of the module</label><select id="kvm-new-speed" v-model="newSpeed" class="field"><option v-for="b in r?.bauds" :key="b" :value="b">{{ b }}</option></select><button id="kvm-speed-set" class="btn btn-sm" type="button" @click="setSpeed">Set the module's speed</button></div>
      <div><label for="kvm-usb_layout" class="label">The source is</label><select id="kvm-usb_layout" v-model="form.usb_layout" class="field w-full" name="usb_layout"><option value="device">A DVR, or not sure: a plain keyboard and mouse (default)</option><option value="computer">A computer: also media keys, F13 to F24 and five mouse buttons, and it can wake from sleep</option></select><p class="muted small mt-1">After a change, the source sees the keyboard and mouse as newly plugged in.</p></div>
      <label class="check"><input v-model="form.split_clicks" type="checkbox" name="split_clicks"> <span>With the absolute mouse, send clicks through a second, relative mouse. For Linux computers that move the pointer but ignore the clicks</span></label>
      <div><label for="kvm-mouse_mode" class="label">Mouse type</label><select id="kvm-mouse_mode" v-model="form.mouse_mode" class="field w-full" name="mouse_mode"><option value="relative">Relative: a plain USB mouse, works with almost every device, also DVRs and firmware screens (default)</option><option value="absolute">Absolute: clicks land exactly where you point, for a computer. Many DVRs take the clicks and ignore the movement</option></select></div>
      <div><label for="kvm-rel_scale" class="label">Relative mouse: pixels per mouse step (empty = 1.0)</label><input id="kvm-rel_scale" v-model="form.rel_scale" class="field w-full" name="rel_scale" type="number" step="any" min="0.1" max="10" data-setting="kvm.rel_scale" placeholder="1.0" autocomplete="off" inputmode="decimal"></div>
      <div><label for="kvm-layout" class="label">Keyboard layout of the source</label><select id="kvm-layout" v-model="form.layout" class="field w-full" name="layout"><option v-for="l in r?.layouts" :key="l.id" :value="l.id">{{ l.name }}</option></select><p id="kvm-layout-note" class="muted small mt-1">Used when TapKVM types for you (Send text, paste, macros). Keys you press yourself are passed on as they are.{{ layoutNote }}</p></div>
      <div><label for="kvm-jiggle_secs" class="label">Keep the source awake: move the mouse a hair every (seconds, 0 or empty = off)</label><input id="kvm-jiggle_secs" v-model="form.jiggle_secs" class="field w-full" name="jiggle_secs" min="0" max="3600" data-setting="kvm.jiggle_secs" placeholder="0" v-bind="NUMBER"><HintText>Stops the source blanking its screen or locking.<template #more>Only while nobody is controlling. The pointer ends where it was. Leave off if the source should lock itself when unattended.</template></HintText></div>
      <div><label for="kvm-type_delay_ms" class="label">Pause after each typed key (ms, empty = 10)</label><input id="kvm-type_delay_ms" v-model="form.type_delay_ms" class="field w-full" name="type_delay_ms" min="0" max="200" data-setting="kvm.type_delay_ms" placeholder="10" v-bind="NUMBER"><p class="muted small mt-1">Raise it if the source drops characters from pasted text.</p></div>
      <template v-if="!serial">
        <label class="check @xl:col-span-2"><input v-model="form.media" type="checkbox" name="media"> <span>Virtual media: also be a USB drive for the source, so disk images can be inserted (see <b>Virtual media</b>)</span></label>
        <div><label for="kvm-usb_speed" class="label">USB speed</label><select id="kvm-usb_speed" v-model="form.usb_speed" class="field w-full" name="usb_speed"><option value="full">Full speed (USB 1.1), like a real keyboard: works with ordinary cables (recommended)</option><option value="high">High speed (USB 2.0): only if a device needs it</option><option value="super">Super speed (USB 3): only on boards whose OTG port supports it</option></select></div>
        <div><label for="kvm-usb_power" class="label">Power for the board</label><select id="kvm-usb_power" v-model="form.usb_power" class="field w-full" name="usb_power" @change="newPower"><option value="self">Its own power supply (PWR IN port)</option><option value="bus">From this USB cable only (no separate supply)</option></select></div>
        <div><label for="kvm-usb_ma" class="label">Current to request from the device (mA)</label><input id="kvm-usb_ma" v-model="form.usb_ma" class="field w-full" name="usb_ma" min="2" max="900" placeholder="100 or 500" data-setting="kvm.usb_ma" v-bind="NUMBER"><p class="muted small mt-1">Empty: 100, or 500 when powered from the cable. At most 500 mA at full or high speed, 900 mA at super speed.</p></div>
        <HintText class="@xl:col-span-2">If the device keeps losing the keyboard/mouse (it disconnects and reconnects), use full speed and a short data cable without adapters.<template #more>Powering TapKVM from the cable saves a power supply if the source's USB port gives enough current (500 mA). Watch the dashboard for undervoltage. TapKVM restarts whenever the source does.</template></HintText>
      </template>
      <div class="row mt-2 @xl:col-span-2"><button v-if="manage" id="kvm-save" class="btn btn-primary" type="submit" :disabled="!r">Save</button><button v-if="can('kvm.control')" id="kvm-end" class="btn" type="button" :disabled="!now?.controller" @click="end">End current control session</button></div>
    </PageForm>
    <MacroEditor />
  </div>
</template>
