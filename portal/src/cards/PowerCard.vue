<script setup lang="ts">
import { computed, reactive, shallowRef, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import PowerActions from '@/components/PowerActions.vue'
import { api, post, rawApi } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { NUMBER, PLAIN } from '@/lib/field'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { PINS_NOTE, powerChip } from '@/lib/power'
import { session } from '@/lib/session'

/** `board`: the serial pins of the board, for the keyboard and mouse card. */
const emit = defineEmits<{ board: [serial: any] }>()
type Pin = 'button' | 'reset' | 'led'
const PINS: { key: Pin; label: string; short: string }[] = [{ key: 'button', label: 'Power button', short: 'power' }, { key: 'reset', label: 'Reset button', short: 'reset' }, { key: 'led', label: 'Power LED (input)', short: 'LED' }]
const power = useLoad(() => api('/api/power'), { perm: 'settings.view|power.control' })
const r = power.data
/** The chips and the lines of the board (D134): the names, and which lines another program uses. Without them, a person types the line. The box gives them only after an unlock, and opening the page never asks for one. */
const gpio = useLoad(() => rawApi('/api/power/gpio').catch(() => ({ chips: [] })), { perm: 'security.manage' })
watch(() => session.elevatedUntil, (t) => { if (t > Date.now()) void gpio.load() })
const chips = computed<any[]>(() => gpio.data.value?.chips ?? [])
const defaults = computed(() => r.value?.board_defaults)
const suggested = computed(() => PINS.filter((p) => defaults.value?.[p.key]))
const suggestion = computed(() => (suggested.value.length
  ? `${defaults.value.board}: ${suggested.value.map((p) => { const d = defaults.value[p.key]; return `${p.short} ${d.pin} (${d.chip} line ${d.line})` }).join(', ')}`
  : `No suggested pins for ${defaults.value?.board || 'this board'}.`))

const form = reactive({
  wol_mac: '', wol_broadcast: '', led_bias: '', button_active_low: false, led_active_low: false, press_ms: '' as number | '', long_ms: '' as number | '',
  chip: { button: '', reset: '', led: '' } as Record<Pin, string>, line: { button: '', reset: '', led: '' } as Record<Pin, number | ''>,
})
function fill() {
  const v = r.value
  for (const k of ['wol_mac', 'wol_broadcast', 'led_bias', 'press_ms', 'long_ms'] as const) (form as any)[k] = v[k] ?? ''
  form.button_active_low = !!v.button_active_low
  form.led_active_low = !!v.led_active_low
  for (const { key } of PINS) { form.chip[key] = v[`${key}_chip`] ?? ''; form.line[key] = v[`${key}_line`] ?? '' }
}
// A press loads the state again: the fields keep what a person typed.
let filled = false
watch(r, (v) => {
  emit('board', v.board_defaults?.serial)
  if (!filled) { filled = true; fill() }
})
const reload = () => { filled = false; return power.load() }

// A chip has its label where the board gives one: it stays the same after a restart.
const chipNames = (pin: Pin): string[] => [...new Set([form.chip[pin], r.value?.[`${pin}_chip`], ...(chips.value.length ? chips.value.map((c) => c.label || c.chip) : r.value?.chips ?? [])])].filter(Boolean)
const chipOf = (pin: Pin) => chips.value.find((c) => c.chip === form.chip[pin] || c.label === form.chip[pin])
const freeLines = (pin: Pin): any[] => (chipOf(pin)?.lines ?? []).filter((l: any) => l.name && !l.used)
function lineNote(pin: Pin): { text: string; bad?: boolean } {
  const c = chipOf(pin), n = form.line[pin]
  if (n === '' || !c) return { text: '' }
  const l = c.lines[Number(n)]
  if (!l) return { text: `${c.label || c.chip} has no line ${n}`, bad: true }
  if (l.used) return { text: `line ${n}${l.name ? ` (${l.name})` : ''} is in use by ${l.consumer || 'the kernel'}`, bad: true }
  return { text: `line ${n}${l.name ? `: ${l.name}` : ''}, free` }
}
function useDefaults() {
  for (const { key } of suggested.value) { form.chip[key] = defaults.value[key].chip; form.line[key] = defaults.value[key].line }
  toast('Board defaults filled in: check them, then Save')
}
const number = (v: number | '') => (v === '' ? null : Number(v))
const values = () => ({
  wol_mac: form.wol_mac.trim(), wol_broadcast: form.wol_broadcast.trim(), led_bias: form.led_bias, button_active_low: form.button_active_low, led_active_low: form.led_active_low,
  press_ms: number(form.press_ms), long_ms: number(form.long_ms),
  ...Object.fromEntries(PINS.flatMap(({ key }) => [[`${key}_chip`, form.chip[key]], [`${key}_line`, number(form.line[key])]])),
})
async function save() {
  await post('/api/power', values())
  toast('Power settings saved')
  await reload()
}
const confirmPins = guard(async () => {
  const pins = PINS.filter((p) => form.line[p.key] !== '').map((p) => `${p.label.replace(' (input)', '')}: ${form.chip[p.key]} line ${form.line[p.key]}`).join(', ')
  if (!(await confirmDialog(`${pins || 'No pin is set'}. Is this right for this board? A wrong pin can press the wrong button or drive another part of the board.`, { title: 'Confirm the power pins', action: 'Confirm the pins' }))) return
  await post('/api/power', { ...values(), confirm_pins: true }) // the person confirms what the form shows
  toast('Pins confirmed: the buttons work again')
  await reload()
})
const led = shallowRef<{ text: string; tone?: string }>({ text: '' })
const testLed = guard(async () => {
  if (form.line.led === '') { led.value = { text: 'Choose the LED line first' }; return }
  led.value = { text: 'Reading…' }
  try {
    const x = await post('/api/power/test-led', { chip: form.chip.led, line: Number(form.line.led), active_low: form.led_active_low, bias: form.led_bias })
    led.value = x.active ? { text: 'reads ON', tone: 'ok' } : { text: 'reads OFF', tone: '' }
  } catch (e) { led.value = { text: (e as Error).message, tone: 'err' } }
})
</script>

<template>
  <div v-if="power.state.value !== 'denied'" id="power-card" class="card" data-section="power">
    <div class="row"><h2 class="!m-0">Power</h2><span class="flex-1" /><span v-if="r" id="power-state" class="chip" :class="powerChip(r)[1]" :title="r.pins_paused ? PINS_NOTE : undefined">{{ powerChip(r)[0] }}</span></div>
    <HintText>Turn the HDMI source on and off from here.<template #more><b>Wake</b> sends a Wake-on-LAN packet over the network (no wiring, but the source must support it and be on the same network). The <b>buttons</b> need a pin of this board wired across the source's power-switch header through an optocoupler or relay: see the hardware guide. <i>Force off</i> and <i>Reset</i> cut the source off without asking it.</template></HintText>
    <p v-if="power.state.value === 'failed'" class="muted">{{ power.error.value }}</p>
    <div v-if="r?.pins_paused" id="power-paused" class="row mt-2"><span class="chip warn">buttons off</span><span class="small">The pins were set for {{ r.pins_paused.was }}. This is {{ r.pins_paused.now }}. {{ r.can_edit ? 'Check the wiring and the lines below, then confirm them.' : 'The buttons stay off until an administrator confirms the pins.' }}</span><button v-if="r.can_edit" id="power-confirm-pins" class="btn btn-sm" type="button" @click="confirmPins">Confirm the pins</button></div>
    <div v-if="r" id="power-actions" class="row mt-2"><PowerActions :power="r" @changed="power.load()" /></div>
    <PageForm v-if="r?.can_edit" id="power-form" class="grid grid-cols-1 @md:grid-cols-2 gap-3 mt-3" :submit="save">
      <div><label for="pw-wol_mac" class="label">Wake-on-LAN: the source's network card address (MAC)</label><input id="pw-wol_mac" v-model="form.wol_mac" class="field w-full font-mono" name="wol_mac" placeholder="00:1a:2b:3c:4d:5e" maxlength="17" data-check="mac" v-bind="PLAIN"></div>
      <div><label for="pw-wol_broadcast" class="label">Broadcast address (empty = whole local network)</label><input id="pw-wol_broadcast" v-model="form.wol_broadcast" class="field w-full font-mono" name="wol_broadcast" placeholder="255.255.255.255" maxlength="15" inputmode="decimal" pattern="((25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)" data-rule="An IPv4 address, like 192.168.1.255" v-bind="PLAIN"></div>
      <div class="@md:col-span-2 row"><span id="pw-defaults" class="small muted">{{ suggestion }}</span><span class="flex-1" /><button id="pw-use-defaults" class="btn btn-sm" type="button" :disabled="!suggested.length" @click="useDefaults">Use board defaults</button></div>
      <div class="@md:col-span-2 grid grid-cols-1 @md:grid-cols-[9rem_1fr_7rem] gap-2 items-end">
        <template v-for="p in PINS" :key="p.key">
          <span class="label !m-0">{{ p.label }}</span>
          <select v-model="form.chip[p.key]" class="field w-full" :name="`${p.key}_chip`" :aria-label="`${p.label}: GPIO chip`"><option v-for="c in chipNames(p.key)" :key="c" :value="c">{{ c }}</option></select>
          <input v-model="form.line[p.key]" class="field w-full" :name="`${p.key}_line`" min="0" max="511" placeholder="line" :aria-label="`${p.label}: GPIO line (empty = not wired)`" :list="`pw-lines-${p.key}`" :data-setting="`power.${p.key}_line`" v-bind="NUMBER">
          <datalist :id="`pw-lines-${p.key}`"><option v-for="l in freeLines(p.key)" :key="l.line" :value="l.line">{{ l.name }}</option></datalist>
          <span :id="`pw-hint-${p.key}`" class="small muted @md:col-[2/-1]"><span :class="{ 'chip err': lineNote(p.key).bad }">{{ lineNote(p.key).text }}</span></span>
        </template>
      </div>
      <div><label for="pw-led_bias" class="label">Power LED: pull resistor</label><select id="pw-led_bias" v-model="form.led_bias" class="field w-full" name="led_bias"><option value="">as the board leaves it</option><option value="pull-up">pull-up</option><option value="pull-down">pull-down</option><option value="none">none</option></select></div>
      <div class="row items-end"><button id="pw-test-led" class="btn btn-sm" type="button" @click="testLed">Read the LED now</button><span id="pw-test-result" class="small" role="status"><span :class="led.tone === undefined ? '' : `chip ${led.tone}`">{{ led.text }}</span></span></div>
      <label class="check"><input v-model="form.button_active_low" type="checkbox" name="button_active_low"> Buttons press when the pin is low</label>
      <label class="check"><input v-model="form.led_active_low" type="checkbox" name="led_active_low"> LED pin is low when the source is on</label>
      <div><label for="pw-press_ms" class="label">Normal press (ms)</label><input id="pw-press_ms" v-model="form.press_ms" class="field w-full" name="press_ms" min="100" max="2000" data-setting="power.press_ms" v-bind="NUMBER"></div>
      <div><label for="pw-long_ms" class="label">Force-off hold (ms)</label><input id="pw-long_ms" v-model="form.long_ms" class="field w-full" name="long_ms" min="3000" max="15000" data-setting="power.long_ms" v-bind="NUMBER"></div>
      <div class="@md:col-span-2"><button class="btn btn-primary" type="submit">Save</button> <span class="muted small">The line number is the GPIO number on the chip (on Raspberry Pi boards: the BCM number, not the header pin number). A line something else on the board uses is refused. Board defaults are suggestions from the board's file: check them against your board before wiring, and use 3.3 V-safe wiring (an optocoupler) only.</span></div>
    </PageForm>
  </div>
</template>
