<script setup lang="ts">
import { computed, onMounted, shallowRef, watchEffect } from 'vue'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import PageForm from '@/components/PageForm.vue'
import ToolButton from '@/components/ToolButton.vue'
import { api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import type { LoadState } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { needrestartChip } from '@/lib/needrestart'
import { can } from '@/lib/session'
import { loadTools, notInstalled, tool, tools, toolsError, useTools } from '@/lib/tools'

const KERNEL: Record<number, string> = { 0: 'unknown', 1: 'running the newest installed kernel', 2: 'a compatible kernel update waits for a restart', 3: 'a newer kernel waits for a restart' }
const t = computed(() => tool('needrestart'))
const last = shallowRef<any>(null)
const checking = shallowRef(false)
const state = shallowRef<LoadState>('loading')
const mode = shallowRef('l')
const load = useTools()

watchEffect(() => { last.value = tools.value?.needrestart_last ?? null })
watchEffect(() => { mode.value = t.value.mode || 'l' })
onMounted(guard(async () => {
  try { await load(); state.value = 'ready' } catch (e) { state.value = 'failed'; throw e }
}))

const services = computed<any[]>(() => (t.value.installed && last.value?.services) || [])
const pages = usePaging(() => services.value)
const chip = computed<[string, string]>(() => {
  if (!tools.value) return ['…', '']
  if (!t.value.supported) return ['not available here', '']
  if (!t.value.installed) return [notInstalled(), 'warn']
  return checking.value ? ['checking…', ''] : needrestartChip(last.value)
})
const rows = computed<[string, unknown][]>(() => {
  const v = last.value
  if (!tools.value) return []
  if (!t.value.supported) return [['Why', `needrestart is not packaged for this system (${tools.value.pm || 'no package manager'}). After updates, restart the device instead.`]]
  if (!t.value.installed) return []
  if (!v) return [['Last check', 'none yet: press Check now (up to two minutes on small boards)']]
  return [
    ['Kernel', `${KERNEL[v.kernel?.status] || 'unknown'}${v.kernel?.reboot && v.kernel.expected ? ` (${v.kernel.running} → ${v.kernel.expected})` : ''}`],
    ['Microcode', v.microcode_reboot ? 'an update waits for a restart' : null],
    ['Login sessions on old libraries', v.sessions?.length ? v.sessions.join(', ') : null],
    ['Last check', fmtTime(v.checked)],
  ]
})

async function check() {
  checking.value = true
  try { last.value = await api('/api/needrestart') } finally { checking.value = false }
}
const checkNow = guard(check)
const busy = shallowRef('')
const restart = guard(async (service: string) => {
  if (!(await confirmDialog(`${service} stops for a moment. Anything connected to it is disconnected.`, { title: `Restart ${service}?`, action: 'Restart' }))) return
  busy.value = service
  try {
    await post('/api/needrestart/restart', { service })
    toast(`${service} restarted`)
    await check()
  } finally { busy.value = '' }
})
async function saveMode() {
  if (mode.value === 'a' && !(await confirmDialog('After each update, services that use a replaced library are restarted right away, which briefly interrupts them. TapKVM itself and the network are never restarted automatically.', { title: 'Restart services automatically?', action: 'Save' }))) return
  await post('/api/needrestart/mode', { mode: mode.value })
  toast('Saved')
  await loadTools()
}
</script>

<template>
  <div v-balance class="grid-forms">
    <div class="card wide" data-section="restarts">
      <div class="row flex-wrap"><h2 class="!m-0">Services needing a restart</h2><span class="flex-1" /><span id="nr-chip" class="chip" :class="chip[1]">{{ chip[0] }}</span><button v-if="t.installed" id="nr-check" class="btn btn-sm" type="button" :disabled="checking" @click="checkNow">Check now</button><ToolButton id="nr-toggle" name="needrestart" /></div>
      <HintText>A running service keeps an old library until it restarts. needrestart (Lynis DEB-0831) lists those services.<template #more>Until then the update's fix is not in effect. TapKVM itself and the network (NetworkManager, wpa_supplicant…) are never restarted from here or automatically: restart the device for those.</template></HintText>
      <KeyValues id="nr-kv" class="mt-2" :rows="rows" />
      <DataTable id="nr-table" class="mt-2" :heads="['Service', '']" :count="services.length" :state="state" :error="toolsError" empty="No service needs a restart.">
        <tr v-for="s in pages.rows" :key="s.name"><td class="font-mono">{{ s.name }}</td><td class="actions"><span v-if="s.protected" class="muted small">restart the device for this one</span><button v-else-if="can('system.manage')" class="btn btn-sm" type="button" :disabled="busy === s.name" @click="restart(s.name)">Restart</button></td></tr>
      </DataTable>
      <PageBar id="nr-pages" :p="pages" />
      <PageForm v-if="t.installed && can('system.manage')" id="nr-mode-form" class="row mt-3 flex-wrap" :submit="saveMode">
        <label class="flex items-center gap-2">After updates <select id="nr-mode" v-model="mode" class="field"><option value="l">only list services (recommended)</option><option value="a">restart them automatically</option></select></label>
        <button class="btn btn-sm" type="submit">Save</button>
      </PageForm>
    </div>
  </div>
</template>
