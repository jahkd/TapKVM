<script setup lang="ts">
import { computed, reactive } from 'vue'
import DataTable from '@/components/DataTable.vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import { ensureElevated } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { NUMBER, PLAIN } from '@/lib/field'
import { confirmFirewall } from '@/lib/firewall'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { fwMerge } from '@/lib/pure.js'
import { can } from '@/lib/session'

interface Rule { port: number; proto: string; from: string; note: string }
const emit = defineEmits<{ changed: [] }>()
const manage = can('security.manage')
const fw = useLoad(() => api('/api/firewall'), { perm: 'settings.view|security.manage' })
const r = fw.data
const usable = computed(() => !!(r.value?.available && r.value.backend))
const chip = computed<[string, string]>(() => {
  const v = r.value
  if (!v) return ['…', '']
  if (!v.available) return ['root helper not running', '']
  if (!v.backend) return ['no firewall tool installed', 'warn']
  return v.active ? ['on', 'ok'] : ['off', 'warn']
})
const notes = computed(() => {
  const v = r.value
  if (!v) return ''
  return [
    v.available && !v.backend && 'This system has no firewall tool. Fix on the check "Firewall filters incoming connections" (Security checks → Checks) installs nftables.',
    ...(v.other ?? []).map((o: string) => `${o} is also running on this device: its rules apply as well as these.`),
    v.enabled && usable.value && !v.active && 'The firewall is on in the settings but not in force yet. It is applied within a few seconds.',
  ].filter(Boolean).join(' ')
})
const rules = computed(() => {
  const row = (x: any, kind: string, mine = -1) => ({ port: `${x.port}/${x.proto}`, from: x.from || 'anyone', note: x.note || '', kind, mine })
  const v = r.value
  return v ? [
    ...(v.ssh_port ? [row({ port: v.ssh_port, proto: 'tcp', note: 'SSH' }, 'always open')] : []),
    ...(v.auto ?? []).map((x: any) => row(x, 'follows the feature')), ...(v.custom ?? []).map((x: any, i: number) => row(x, 'your rule', i)),
  ] : []
})
/** After a change, the page proves that it still reaches the box. Without that proof the box puts the old rules back. */
async function apply(enabled: boolean, custom: Rule[]) {
  await ensureElevated() // the proof cannot wait for a code
  await post('/api/firewall', { enabled, rules: custom })
  toast((await confirmFirewall()) ? 'Firewall updated' : 'This page lost the device after the change. The change is undone within a minute.')
  await fw.load()
  emit('changed')
}
const toggle = guard(async () => {
  if (r.value.enabled && !(await confirmDialog('Turn the firewall off? Every listening port on this device becomes reachable on the network.', { title: 'Turn off the firewall', action: 'Turn off', danger: true, check: true }))) return
  await apply(!r.value.enabled, r.value.custom)
})
const EMPTY = { port: '' as number | '', proto: 'tcp', from: '', note: '' }
const form = reactive({ ...EMPTY })
async function add() {
  const rule = { port: Number(form.port), proto: form.proto, from: form.from.trim(), note: form.note.trim() }
  const m = fwMerge(r.value.custom, rule)
  if (m.replaced && !(await confirmDialog(`There is already a rule for ${rule.port}/${rule.proto} from ${rule.from || 'anyone'}. Replace it with this one?`, { title: 'Replace the rule?', action: 'Replace' }))) return
  await apply(r.value.enabled, m.rules)
  Object.assign(form, EMPTY)
}
const close = guard((i: number) => apply(r.value.enabled, r.value.custom.filter((_: unknown, n: number) => n !== i)))
</script>

<template>
  <div v-if="fw.state.value !== 'denied'" id="fw-card" class="card wide" data-section="firewall">
    <div class="row"><h2 class="!m-0">Firewall</h2><span class="flex-1" /><span id="fw-state" class="small"><span class="chip" :class="chip[1]">{{ chip[0] }}</span> <span v-if="usable && r.active" class="muted">{{ r.backend }}</span></span></div>
    <HintText>While on, only the ports listed here are reachable from the network. Everything else on this device is blocked.<template #more>The ports of TapKVM's own features open and close by themselves when you turn the feature on or off. SSH and this admin page always stay open, so the firewall cannot lock you out. A change is undone after a minute unless this page can still reach the device.</template></HintText>
    <p v-if="notes" id="fw-note" class="banner warn mt-2">{{ notes }}</p>
    <DataTable id="fw-rules" class="mt-2" :heads="['Port', 'From', 'For', '']" :count="rules.length" :state="fw.state.value" :error="fw.error.value" empty="No rules yet.">
      <tr v-for="(x, i) in rules" :key="i"><td class="font-mono">{{ x.port }}</td><td class="font-mono">{{ x.from }}</td><td>{{ x.note }} <span class="muted small">{{ x.kind }}</span></td><td class="text-right"><button v-if="manage && x.mine >= 0" class="btn btn-sm" type="button" @click="close(x.mine)">Close</button></td></tr>
    </DataTable>
    <PageForm v-if="manage && usable" id="fw-add" class="row mt-3" :submit="add">
      <input id="fw-port" v-model="form.port" class="field w-24" name="port" min="1" max="65535" placeholder="Port" required aria-label="Port" data-setting="firewall.port" v-bind="NUMBER">
      <select id="fw-proto" v-model="form.proto" class="field" name="proto" aria-label="Protocol"><option>tcp</option><option>udp</option></select>
      <input id="fw-from" v-model="form.from" class="field flex-1 min-w-40 font-mono" name="from" placeholder="From (empty = anyone), e.g. 192.168.1.0/24" maxlength="49" aria-label="Allowed from (empty = anyone)" v-bind="PLAIN">
      <input id="fw-note-text" v-model="form.note" class="field flex-1 min-w-40" name="note" placeholder="What it is for" maxlength="48" aria-label="What it is for" data-check="fwnote" v-bind="PLAIN">
      <button class="btn btn-sm" type="submit">Open this port</button>
    </PageForm>
    <div class="row mt-3"><button v-if="manage && usable" id="fw-toggle" class="btn" :class="{ 'btn-primary': !r.enabled }" type="button" @click="toggle">{{ r.enabled ? 'Turn the firewall off' : 'Turn the firewall on' }}</button><span v-if="r && !r.enabled" class="muted small">Off: every listening port on this device is reachable on the network.</span></div>
  </div>
</template>
