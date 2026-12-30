<script setup lang="ts">
import { computed } from 'vue'
import DataTable from '@/components/DataTable.vue'
import HintText from '@/components/HintText.vue'
import { api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { fromOldLink } from '@/lib/pages'
import { can } from '@/lib/session'

const { data, state, error, load } = useLoad(() => api('/api/automations'), { perm: 'settings.view' })
const rows = computed<any[]>(() => data.value?.automations ?? [])
const change = guard(async (a: any, box: HTMLInputElement) => {
  const on = box.checked
  try {
    await post(`/api/automations/${encodeURIComponent(a.id)}`, { on })
    toast(on ? 'Switched on' : 'Switched off')
  } catch (e) {
    box.checked = a.on // refused: show what is still in force
    throw e
  } finally {
    await load()
  }
})
</script>

<template>
  <div v-balance class="grid-forms">
    <div class="card wide" data-section="automations">
      <div class="row"><h2 class="!m-0">Automations</h2><span class="flex-1" /><button id="au2-refresh" class="btn btn-sm" type="button" @click="load">Refresh</button></div>
      <HintText>What TapKVM does by itself when something happens.<template #more>Switch the ones with a switch here. The rest are set up on their own page. A few protect the device and are always on.</template></HintText>
      <DataTable id="au2-table" :heads="['Automation', 'State', '']" :count="rows.length" :state="state" :error="error" empty="No automations.">
        <tr v-for="a in rows" :key="a.id">
          <td><b>{{ a.title }}</b><div class="muted small">{{ a.what }}</div></td>
          <td><span class="chip" :class="{ ok: a.on }">{{ a.state }}</span></td>
          <td class="actions">
            <label v-if="a.switch && can(a.set_perm)" class="check"><input type="checkbox" :aria-label="a.title" :checked="a.on" @change="change(a, $event.target as HTMLInputElement)"> on</label>
            <RouterLink v-if="a.link" class="btn btn-sm" :to="fromOldLink('/', a.link) ?? a.link">Settings</RouterLink>
          </td>
        </tr>
      </DataTable>
    </div>
  </div>
</template>
