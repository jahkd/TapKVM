<script setup lang="ts">
import { computed, shallowRef } from 'vue'
import DataTable from '@/components/DataTable.vue'
import HintText from '@/components/HintText.vue'
import { api } from '@/lib/api'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { runJob } from '@/lib/jobs'
import { useLoad } from '@/lib/load'

const CHIP: Record<string, [string, string]> = { ok: ['healthy', 'ok'], unknown: ['partly unknown', ''], warn: ['warning', 'warn'], fail: ['failing', 'err'] }
const { data, state, error, load } = useLoad(() => api('/api/health'), { perm: 'dashboard.view' })
const checking = shallowRef(false)
const chip = computed(() => (checking.value ? ['checking…', ''] : data.value ? CHIP[data.value.worst] ?? ['not checked', ''] : ['…', '']))
const items = computed<any[]>(() => data.value?.items ?? [])

const check = guard(async () => {
  checking.value = true
  try {
    const j = await runJob('health', 120)
    if (!j.ok) throw new Error(j.result || 'the check failed')
  } finally {
    checking.value = false
    await load()
  }
})
</script>

<template>
  <div v-balance class="grid-forms">
    <div class="card wide" data-section="health">
      <div class="row"><h2 class="!m-0">Health</h2><span class="flex-1" /><span id="hl-chip" class="chip" :class="chip[1]">{{ chip[0] }}</span><button id="hl-run" class="btn btn-sm" type="button" :disabled="checking || data?.job?.running" @click="check">Check now</button></div>
      <HintText>
        Disks and file systems, checked {{ data ? (data.checked ? fmtTime(data.checked) : 'never') : '…' }}.
        <template #more>SD cards do not report wear, so for them TapKVM watches the kernel's I/O errors and a root file system turned read-only. Once a month, a slow read test of the whole system disk finds places that cannot be read. To run it now, go to <RouterLink to="/system/jobs">Jobs</RouterLink>. Problems are logged (and alerted, if set up) when they appear. The schedule is under <RouterLink to="/system/jobs">Jobs</RouterLink>.</template>
      </HintText>
      <DataTable id="hl-table" :heads="['What', 'Status', 'Details']" :count="items.length" :state="state" :error="error" empty="No health check yet: press Check now.">
        <tr v-for="i in items" :key="i.title"><td><b>{{ i.title }}</b></td><td><span class="chip" :class="CHIP[i.status]?.[1]">{{ CHIP[i.status]?.[0] ?? i.status }}</span></td><td class="small">{{ i.detail }}</td></tr>
      </DataTable>
    </div>
  </div>
</template>
