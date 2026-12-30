<script setup lang="ts">
import { reactive, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import ResultsDialog from '@/components/ResultsDialog.vue'
import SavedPassword from '@/components/SavedPassword.vue'
import { withRisk } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { openDialog } from '@/lib/ask'
import { toast } from '@/lib/dialogs'
import { PLAIN } from '@/lib/field'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { can } from '@/lib/session'

const manage = can('settings.manage')
const alerts = useLoad(() => api('/api/alerts'), { perm: 'settings.view' })
const TEXT = [
  { key: 'webhook_url', name: 'webhook_url', label: 'Webhook URL (JSON POST)', hint: 'https://…', mode: 'url' }, { key: 'ntfy_url', name: 'ntfy_url', label: 'ntfy topic URL', hint: 'https://ntfy.sh/your-secret-topic', mode: 'url' },
  { key: 'smtp_url', name: 'smtp_url', label: 'SMTP server', hint: 'smtps://mail.example.com:465', mode: 'url' }, { key: 'email_to', name: 'alert_to', label: 'E-mail to (comma-separated)', hint: 'me@example.com', mode: 'email' },
  { key: 'smtp_user', name: 'smtp_login', label: 'SMTP user' },
] as const
const form = reactive<Record<string, string>>({ webhook_url: '', ntfy_url: '', smtp_url: '', email_to: '', smtp_user: '', email_from: '', min_level: 'error', address_change: '0', syslog_target: '', syslog_min_level: 'warn' })
const secret = reactive({ password: '', clear: false })
watch(alerts.data, (r) => {
  for (const k of Object.keys(form)) if (r[k] !== undefined && r[k] !== null) form[k] = String(r[k])
  Object.assign(secret, { password: '', clear: false })
})
async function save() {
  await withRisk('/api/alerts', { ...form, ...(secret.password ? { smtp_password: secret.password } : {}), ...(secret.clear ? { clear_smtp_password: true } : {}) })
  toast('Alert settings saved')
  await alerts.load()
}
const test = guard(async () => {
  const { results } = await post('/api/alerts/test')
  await openDialog(ResultsDialog, { title: 'Test alert', results }).catch(() => {})
})
</script>

<template>
  <div class="card" data-section="alerts">
    <div class="row"><h2 class="!m-0">Alerts &amp; log forwarding</h2><span class="flex-1" /><span v-if="alerts.data.value" id="al-channels" class="muted small">{{ alerts.data.value.channels.length ? `active: ${alerts.data.value.channels.join(', ')}` : 'no destination set' }}</span></div>
    <HintText>Errors and warnings are sent out in batches, at most once per 30 minutes per message.<template #more>Errors: input lost for a minute, failed saves, audit problems. Warnings: Wi-Fi fallback, power and clock. Retried when offline. Sent with <code>curl</code>.</template></HintText>
    <PageForm id="al-form" class="grid gap-x-4 @md:grid-cols-2" :submit="save">
      <div v-for="f in TEXT" :key="f.key"><label :for="`al-${f.name}`" class="label">{{ f.label }}</label><input :id="`al-${f.name}`" v-model="form[f.key]" class="field w-full" :name="f.name" :placeholder="'hint' in f ? f.hint : ''" :inputmode="'mode' in f ? f.mode : 'text'" v-bind="PLAIN"></div>
      <SavedPassword id="al-smtp_password" v-model="secret.password" v-model:clear="secret.clear" name="smtp_password" label="SMTP password" :saved="!!alerts.data.value?.smtp_password_set" />
      <div><label for="al-alert_from" class="label">From address</label><input id="al-alert_from" v-model="form.email_from" class="field w-full" name="alert_from" placeholder="tapkvm@hostname" inputmode="email" v-bind="PLAIN"></div>
      <div><label for="al-min_level" class="label">Send</label><select id="al-min_level" v-model="form.min_level" class="field w-full" name="min_level"><option value="error">errors + important warnings</option><option value="warn">all warnings and errors</option></select></div>
      <div><label for="al-network_move" class="label">New network address</label><select id="al-network_move" v-model="form.address_change" class="field w-full" name="network_move"><option value="0">no alert</option><option value="1">send an alert</option></select></div>
      <div><label for="al-syslog_target" class="label">Remote syslog (host[:port], UDP)</label><input id="al-syslog_target" v-model="form.syslog_target" class="field w-full" name="syslog_target" placeholder="logs.lan:514" v-bind="PLAIN"></div>
      <div><label for="al-syslog_min_level" class="label">Syslog level</label><select id="al-syslog_min_level" v-model="form.syslog_min_level" class="field w-full" name="syslog_min_level"><option value="info">info and above</option><option value="warn">warnings and errors</option><option value="error">errors only</option></select></div>
      <div v-if="manage" class="row mt-3 @md:col-span-2"><button id="al-save" class="btn btn-primary" type="submit" :disabled="!alerts.data.value">Save</button><button id="al-test" class="btn" type="button" @click="test">Send test alert</button></div>
    </PageForm>
  </div>
</template>
