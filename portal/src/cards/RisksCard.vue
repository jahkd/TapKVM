<script setup lang="ts">
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import HintText from '@/components/HintText.vue'
import { api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { can } from '@/lib/session'

const risks = useLoad(() => api('/api/risk'), { perm: 'settings.view' })
const pages = usePaging<any>(() => risks.data.value?.accepted)
const reset = guard(async (x: any) => {
  await post('/api/risk/reset', { code: x.code, target: x.target || '' })
  toast('Reset: it asks again next time')
  await risks.load()
})
</script>

<template>
  <div class="card" data-section="risks">
    <h2>Accepted risks</h2>
    <DataTable id="risk-list" :heads="['Risk', 'Accepted by', '']" :count="risks.data.value?.accepted.length ?? 0" :state="risks.state.value" :error="risks.error.value" empty="No risk is accepted on this device.">
      <tr v-for="x in pages.rows" :key="`${x.code} ${x.target}`"><td>{{ x.title }}<div v-if="x.target" class="muted small">{{ x.target }}</div></td><td class="muted small">{{ x.by }}{{ x.at ? `, ${fmtTime(x.at)}` : '' }}</td><td class="text-right"><button v-if="can('settings.manage')" class="btn btn-sm" type="button" @click="reset(x)">Reset</button></td></tr>
    </DataTable>
    <PageBar id="risk-pages" :p="pages" />
    <HintText>Actions that can do harm ask first.<template #more>The ones accepted for good (a recording folder, updating a package-managed install, video beyond the board's limits) are listed here. Reset makes them ask again.</template></HintText>
  </div>
</template>
