<script setup lang="ts">
import { computed, onMounted, reactive, shallowRef, watch } from 'vue'
import DataTable from '@/components/DataTable.vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import ToolButton from '@/components/ToolButton.vue'
import { api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { f2bError } from '@/lib/pure.js'
import { can } from '@/lib/session'
import { notInstalled, tool, tools, toolsError, useTools } from '@/lib/tools'

const manage = can('security.manage')
const t = computed(() => tool('fail2ban'))
const f2b = useLoad(() => api('/api/fail2ban'), { perm: 'compliance.view', now: false })
const r = f2b.data
const readBans = async () => { if (t.value.supported) await f2b.load() }
const refresh = guard(useTools(readBans))
onMounted(refresh)
const jails = computed<any[]>(() => r.value?.jails ?? [])
const chip = computed<[string, string]>(() => {
  if (!tools.value) return ['…', '']
  if (!t.value.supported) return ['not available here', '']
  if (!r.value) return ['…', '']
  if (!r.value.installed) return [notInstalled(), 'warn']
  if (!r.value.active) return ['installed, not running', 'warn']
  const banned = jails.value.reduce((n, j) => n + (j.banned_now || 0), 0)
  return [banned ? `${banned} banned now` : 'on, nothing banned', 'ok']
})
const memory = computed(() => tools.value?.mem_mb)
const unban = guard(async (jail: string, ip: string) => {
  await post('/api/fail2ban/unban', { jail, ip })
  toast(`${ip} unbanned`)
  await refresh()
})

const form = reactive({ maxretry: 5 as number | '', findtime_min: 10 as number | '', bantime_min: 60 as number | '', ignoreip: '' })
const problem = shallowRef('')
watch(r, (v) => {
  const l = v?.limits ?? {}
  Object.assign(form, { maxretry: l.maxretry ?? 5, findtime_min: l.findtime_min ?? 10, bantime_min: l.bantime_min ?? 60, ignoreip: (l.ignoreip ?? []).join(' ') })
})
const addresses = () => form.ignoreip.split(/[\s,]+/).filter(Boolean)
function addMine() {
  const ip = r.value?.your_ip
  if (ip && !addresses().includes(ip)) form.ignoreip = [...addresses(), ip].join(' ')
}
async function save() {
  const v = { maxretry: Number(form.maxretry), findtime_min: Number(form.findtime_min), bantime_min: Number(form.bantime_min), ignoreip: addresses() }
  problem.value = f2bError(v)
  if (problem.value) return
  await post('/api/fail2ban/settings', v)
  toast('Saved. fail2ban reloaded.')
  await refresh()
}
</script>

<template>
  <div v-balance class="grid-forms">
    <div class="card wide" data-section="bans">
      <div class="row flex-wrap"><h2 class="!m-0">Fail2ban</h2><span class="flex-1" /><span id="f2-chip" class="chip" :class="chip[1]">{{ chip[0] }}</span><button id="f2-refresh" class="btn btn-sm" type="button" @click="refresh">Refresh</button><ToolButton id="f2-toggle" name="fail2ban" :after="readBans" /></div>
      <HintText>Bans an address at the firewall after repeated failed SSH logins (Lynis DEB-0880).<template #more>It uses its own firewall table, so TapKVM's firewall rules and fail2ban's bans never replace each other. The device itself (loopback) is never banned.</template></HintText>
      <p v-if="memory && memory < 1024" id="f2-mem" class="small mt-1">This device has {{ memory }} MB of memory. fail2ban keeps about 30–40 MB of it in use.</p>
      <p v-if="toolsError" class="muted small mt-2">Could not load this list: {{ toolsError }}</p>
      <DataTable v-if="t.supported" id="f2-table" class="mt-2" fold="mid" :heads="['Jail', 'Failed now / total', 'Banned now / total', 'Banned addresses']" :count="jails.length" :state="f2b.state.value" :error="f2b.error.value" empty="No jail is running.">
        <tr v-for="j in jails" :key="j.name"><td class="font-mono">{{ j.name }}</td><td>{{ j.failed_now }} / {{ j.failed_total }}</td><td>{{ j.banned_now }} / {{ j.banned_total }}</td><td><div v-for="ip in j.banned" :key="ip"><span class="font-mono">{{ ip }}</span> <button v-if="manage" class="btn btn-sm" type="button" @click="unban(j.name, ip)">Unban</button></div><template v-if="!j.banned?.length">–</template></td></tr>
      </DataTable>
    </div>
    <div v-if="t.supported && r?.installed" id="f2-limits-card" class="card wide" data-section="limits">
      <h2>Limits</h2>
      <PageForm id="f2-form" class="mt-2 grid gap-2 @xl:grid-cols-3" :submit="save">
        <label class="label">Failed logins before a ban<input v-model="form.maxretry" class="field w-full" name="maxretry" type="number" min="2" max="20" required data-setting="fail2ban.maxretry" autocomplete="off" inputmode="numeric"></label>
        <label class="label">Counted over (minutes)<input v-model="form.findtime_min" class="field w-full" name="findtime_min" type="number" min="1" max="1440" required data-setting="fail2ban.findtime_min" autocomplete="off" inputmode="numeric"></label>
        <label class="label">Ban length (minutes)<input v-model="form.bantime_min" class="field w-full" name="bantime_min" type="number" min="1" max="10080" required data-setting="fail2ban.bantime_min" autocomplete="off" inputmode="numeric"></label>
        <label class="label @xl:col-span-3">Never ban these addresses or networks (space separated, e.g. 192.168.1.0/24)<input v-model="form.ignoreip" class="field w-full font-mono" name="ignoreip" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false"></label>
        <p v-if="problem" id="f2-err" class="small text-red-600 @xl:col-span-3">{{ problem }}</p>
        <div class="row @xl:col-span-3"><button id="f2-mine" class="btn btn-sm" type="button" @click="addMine">Add my address</button><span class="flex-1" /><button v-if="manage" class="btn btn-sm btn-primary" type="submit">Save</button></div>
      </PageForm>
    </div>
  </div>
</template>
