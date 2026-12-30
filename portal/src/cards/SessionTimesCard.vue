<script setup lang="ts">
import { reactive, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import { api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { NUMBER, limits } from '@/lib/field'
import { useLoad } from '@/lib/load'
import { can, session } from '@/lib/session'

const FIELDS = [['ss-max', 'max_hours', 'Session length (hours)'], ['ss-idle', 'idle_minutes', 'Sign out when idle (minutes)'], ['ss-elev', 'elevated_minutes', 'Elevated for (minutes)'], ['ss-app', 'app_token_days', 'App sign-ins last (days)']] as const
const times = useLoad(() => api('/api/session-times'), { perm: 'settings.view' })
const form = reactive<Record<string, number | ''>>({ max_hours: '', idle_minutes: '', elevated_minutes: '', app_token_days: '' })
const fill = (v: any) => { for (const [, k] of FIELDS) form[k] = v[k] }
watch(times.data, (t) => fill(t.settings))
async function save() {
  await post('/api/session-times', { ...form })
  session.elevatedMinutes = Number(form.elevated_minutes) // the unlock dialog says the new time
  toast('Session times saved')
  await times.load()
}
</script>

<template>
  <div class="card" data-section="times">
    <h2>Sign-in sessions</h2>
    <PageForm id="ss-form" :submit="save">
      <div class="grid gap-2 @md:grid-cols-2 @4xl:grid-cols-4">
        <div v-for="[id, key, label] in FIELDS" :key="id"><label class="label" :for="id">{{ label }}</label><input :id="id" v-model="form[key]" class="field w-full" required v-bind="{ ...NUMBER, ...limits(times.data.value?.limits, key) }"></div>
      </div>
      <HintText>Session length and app sign-ins (desktop and TV apps) apply to new sign-ins. Idle sign-out and the elevated time apply at once.<template #more>Defaults: 12 hours, 30 minutes, 20 minutes and 90 days. Shorter is safer. Lowering the app sign-ins also shortens the ones already issued. Saving needs your password.</template></HintText>
      <p v-if="can('security.manage')" class="mt-3 flex gap-2"><button class="btn btn-primary" type="submit" :disabled="!times.data.value">Save</button><button id="ss-defaults" class="btn" type="button" :disabled="!times.data.value" @click="fill(times.data.value.defaults)">Defaults</button></p>
    </PageForm>
  </div>
</template>
