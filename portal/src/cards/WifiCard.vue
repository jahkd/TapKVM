<script setup lang="ts">
import { computed, nextTick, reactive, shallowRef, useTemplateRef } from 'vue'
import KeyValues from '@/components/KeyValues.vue'
import PageForm from '@/components/PageForm.vue'
import { post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { PLAIN } from '@/lib/field'
import { guard } from '@/lib/guard'
import { can } from '@/lib/session'
import { strength } from '@/lib/signal'
import type { useWifi } from '@/lib/wifi'

const { wifi } = defineProps<{ wifi: ReturnType<typeof useWifi> }>()
const manage = can('network.manage')
const w = computed(() => wifi.data.value)
const scanned = shallowRef<any[] | null>(null)
const networks = computed<any[]>(() => scanned.value ?? w.value?.networks ?? [])
const rows = computed<[string, unknown][]>(() => (w.value ? [
  ['Mode', w.value.mode === 'hotspot' ? `setup hotspot "${w.value.hotspot_ssid}"` : 'client'], ['Connected to', w.value.ssid ? `${w.value.ssid} (${w.value.signal ?? '?'} %)` : '–'],
  ['IP', w.value.ip], ['Connecting', w.value.connecting], ['Last error', w.value.last_error],
] : [['Status', wifi.error.value || 'Loading…']]))

const form = reactive({ open: false, ssid: '', password: '', hidden: false, picked: '' })
const shown = shallowRef(false)
const nameField = useTemplateRef<HTMLInputElement>('nameField')
const passField = useTemplateRef<HTMLInputElement>('passField')
async function pick(ssid: string) {
  Object.assign(form, { open: true, ssid, picked: ssid, hidden: false })
  await nextTick()
  passField.value?.focus()
}
/** A network that does not send its name: a person types it. */
async function other() {
  Object.assign(form, { open: true, ssid: '', password: '', picked: '', hidden: true })
  await nextTick()
  nameField.value?.focus()
}
const scanning = shallowRef(false)
const scan = guard(async () => {
  scanning.value = true
  try { scanned.value = (await post('/api/wifi/scan')).networks ?? [] } finally { scanning.value = false }
})
async function connect() {
  if (!(await confirmDialog(`Switch Wi-Fi to "${form.ssid}"? If it fails, the device falls back to saved networks or the setup hotspot.`, { title: 'Switch Wi-Fi', action: 'Switch' }))) return
  await post('/api/wifi/connect', { ssid: form.ssid, password: form.password || null, hidden: form.hidden })
  form.password = ''
  toast('Connecting… this page may lose connection if the device changes network.')
}
const forget = guard(async (ssid: string) => {
  if (!(await confirmDialog(`Forget "${ssid}"?`, { title: 'Forget network', action: 'Forget', danger: true }))) return
  await post('/api/wifi/forget', { ssid })
  await wifi.load()
})
</script>

<template>
  <div class="card wide" data-section="wifi">
    <div class="row"><h2 class="!m-0">Wi-Fi</h2><span class="flex-1" /><template v-if="manage"><button id="w-other" class="btn btn-sm" type="button" @click="other">Other network…</button><button id="w-scan" class="btn btn-sm" type="button" :disabled="scanning" @click="scan">Scan</button></template></div>
    <KeyValues id="w-kv" class="my-2" :rows="rows" />
    <div id="w-list">
      <component :is="manage ? 'button' : 'div'" v-for="n in networks" :key="n.ssid" :type="manage ? 'button' : undefined" class="net w-full text-left" :class="{ sel: form.picked === n.ssid }" :aria-pressed="manage ? form.picked === n.ssid : undefined" @click="manage && pick(n.ssid)"><span class="bars" role="img" :aria-label="`Signal ${strength(n.signal)} of 4`"><i v-for="i in 4" :key="i" :class="{ on: i <= strength(n.signal) }" /></span><span class="ssid">{{ n.ssid }}</span><span class="muted">{{ n.security }}{{ n.saved ? ' · saved' : '' }}</span></component>
      <p v-if="w && !networks.length" class="muted">{{ scanned ? 'No Wi-Fi networks found. Press Scan to look again.' : 'No scan results yet. Press Scan.' }}</p>
    </div>
    <PageForm v-if="manage && form.open" id="w-form" class="row mt-2" :submit="connect">
      <input id="w-ssid" ref="nameField" v-model="form.ssid" class="field" placeholder="network" required name="wifi_ssid" aria-label="Network name" data-check="ssid" aria-describedby="w-bytes" v-bind="PLAIN">
      <input id="w-pass" ref="passField" v-model="form.password" class="field" :type="shown ? 'text' : 'password'" placeholder="password (empty for open)" name="wifi_psk" aria-label="Wi-Fi password" data-check="psk" aria-describedby="w-bytes" autocomplete="new-password" data-lpignore="true" data-1p-ignore>
      <label class="check"><input v-model="shown" type="checkbox"> Show</label><label class="check"><input id="w-hidden" v-model="form.hidden" type="checkbox"> Hidden network</label>
      <button id="w-connect" class="btn btn-primary" type="submit">Connect</button>
      <p id="w-bytes" class="muted small w-full">Name up to 32 bytes, password 8 to 63 bytes (plain letters count 1, accented letters and emoji 2 to 4). An empty password joins an open network.</p>
    </PageForm>
    <h3>Saved networks</h3>
    <div id="w-saved">
      <div v-for="s in w?.saved" :key="s" class="row my-1"><span class="flex-1">{{ s }}</span><button v-if="manage" class="btn btn-sm btn-danger" type="button" @click="forget(s)">Forget</button></div>
      <p v-if="w && !w.saved?.length" class="muted">No saved networks.</p>
    </div>
  </div>
</template>
