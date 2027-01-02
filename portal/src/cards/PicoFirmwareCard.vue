<script setup lang="ts">
import { computed } from 'vue'
import { RouterLink } from 'vue-router'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import { ensureElevated } from '@/lib/actions'
import { api } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { PICO_UPDATE, usePico } from '@/lib/pico'
import { picoOffer } from '@/lib/pure.js'
import { can } from '@/lib/session'

/** What the last look at GitHub found (`/api/update`), and a way to look again. */
const props = defineProps<{ github: any }>()
const emit = defineEmits<{ looked: [] }>()

const manage = can('security.manage')
const kvm = useLoad(() => api('/api/kvm'), { perm: 'settings.view' })
const { working, percent, run } = usePico(() => kvm.load())

const firmware = computed<any>(() => kvm.data.value?.firmware)
const pico = computed<any>(() => firmware.value?.pico)
const last = computed<any>(() => props.github?.last)
const files = computed<any[]>(() => Object.values(last.value?.firmware ?? {}))
const offer = computed(() => picoOffer(pico.value, firmware.value?.packaged, last.value))
const ready = computed(() => kvm.data.value?.enabled && kvm.data.value?.adapter === 'bridge' && kvm.data.value?.serial_port)
const blocked = computed(() => !!working.value || !!firmware.value?.busy || !!kvm.data.value?.controller)
const rows = computed<[string, unknown][]>(() => [
  ['Connected board', pico.value ? pico.value.board : ready.value ? 'no answer yet' : 'none set up'],
  ['Firmware on it', pico.value ? pico.value.version ?? 'none that it can run' : null],
  ['Comes with TapKVM', firmware.value?.packaged],
  ['Newest at GitHub', last.value?.firmware ? last.value.latest : last.value?.latest ? `no Pico firmware in release ${last.value.latest}` : 'not checked yet'],
  ['Last checked', last.value?.checked ? fmtTime(last.value.checked) : 'never'],
])
const state = computed(() => {
  if (working.value === 'newest' && !percent.value) return 'downloading and checking…'
  if (percent.value != null || firmware.value?.percent != null) return `installing… ${percent.value ?? firmware.value.percent} %`
  return working.value || firmware.value?.busy ? 'asking the Pico…' : ''
})

const look = guard(async () => {
  toast('Asking GitHub…')
  const o = await api('/api/update/github')
  toast(o.firmware ? `The newest Pico firmware is ${o.latest}` : `Release ${o.latest || '?'} has no Pico firmware`)
  emit('looked')
  if (manage && ready.value && !blocked.value) await run('check')
})
const newest = guard(async () => {
  const again = offer.value.newest === 'Reinstall'
  if (!(await confirmDialog(`TapKVM downloads firmware ${last.value.latest} for this board from ${props.github.repo} and checks its signature. Then it sends the firmware over the serial wires. ${PICO_UPDATE}`, { title: again ? 'Reinstall the firmware of the Pico?' : 'Install the newest firmware on the Pico?', action: again ? 'Download and reinstall' : 'Download and install' }))) return
  await ensureElevated()
  await run('newest')
})
const packaged = guard(async () => {
  if (!(await confirmDialog(`TapKVM sends its own firmware ${firmware.value.packaged} over the serial wires. ${PICO_UPDATE}`, { title: `${offer.value.packaged} the firmware that comes with TapKVM?`, action: offer.value.packaged ?? undefined }))) return
  await ensureElevated()
  await run('update')
})
</script>

<template>
  <div id="pico-card" class="card" data-section="pico">
    <h2>Pico firmware</h2>
    <HintText>For a Raspberry Pi Pico, Pico W, Pico 2 or Pico 2 W that plays keyboard and mouse.<template #more>The firmware comes from the repository of "Update TapKVM". TapKVM sees which board is connected and takes the file for it. It installs only firmware that the project signed, and never an older version. The Pico checks the signature too.</template></HintText>
    <KeyValues id="pico-kv" class="mt-2" :rows="rows" />
    <p v-if="kvm.state.value === 'failed'" class="muted small mt-1">{{ kvm.error.value }}</p>
    <p v-else-if="kvm.data.value && !ready" id="pico-setup" class="small mt-1">First select the TapKVM HID bridge and its serial port in <RouterLink class="link" to="/settings/remote">Settings → Remote control</RouterLink>.</p>
    <p v-else-if="kvm.data.value?.controller" class="small mt-1">{{ kvm.data.value.controller.user }} has control now. An install waits until nobody has control.</p>
    <p id="pico-state" class="small mt-1" role="status">{{ state }}</p>
    <div class="row mt-2">
      <button id="pico-check" class="btn" type="button" :disabled="!!working" @click="look">Check now</button>
      <template v-if="manage && pico">
        <button v-if="offer.newest" id="pico-newest" class="btn btn-primary" type="button" :disabled="blocked" @click="newest">{{ offer.newest }} {{ last.latest }} from GitHub</button>
        <button v-if="offer.packaged" id="pico-packaged" class="btn" type="button" :disabled="blocked" @click="packaged">{{ offer.packaged }} {{ firmware.packaged }} of TapKVM</button>
      </template>
    </div>
    <div v-if="files.length" id="pico-files" class="small mt-2">First install, with the BOOTSEL button: <template v-for="(f, n) in files" :key="f.name">{{ n ? ', ' : '' }}<a class="link" :href="f.url" target="_blank" rel="noopener noreferrer">{{ f.name }}</a></template></div>
  </div>
</template>
