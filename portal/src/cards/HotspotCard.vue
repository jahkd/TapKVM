<script setup lang="ts">
import { computed, reactive, shallowRef } from 'vue'
import PageForm from '@/components/PageForm.vue'
import { post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { PLAIN } from '@/lib/field'
import { guard } from '@/lib/guard'
import { hotspotPassError, samePassword } from '@/lib/pure.js'
import { can } from '@/lib/session'
import type { useWifi } from '@/lib/wifi'

const { wifi } = defineProps<{ wifi: ReturnType<typeof useWifi> }>()
const w = computed(() => wifi.data.value)
const running = computed(() => w.value?.mode === 'hotspot')
/** Without Wi-Fi, or with a Wi-Fi that cannot be an access point, the card says why. */
const why = computed(() => (w.value?.hotspot_available === false ? w.value.hotspot_unavailable || 'not available on this device' : ''))
const form = reactive({ ssid: '', password: '', again: '' })
const shown = shallowRef(false)
const check = () => {
  const message = hotspotPassError(form.password, form.again)
  return message ? { name: samePassword(form.password, form.again) ? 'hotspot_psk' : 'hotspot_psk2', message } : null
}
async function save() {
  if (form.password && running.value && !(await confirmDialog('The hotspot is running: it restarts with the new password, and devices on it (this browser too, if it uses the hotspot) must join again with the new password.', { title: 'Change the hotspot password', action: 'Change password', check: true, checkLabel: 'I have the new password written down' }))) return
  await post('/api/hotspot', { ssid: form.ssid || null, password: form.password || null })
  Object.assign(form, { password: '', again: '' })
  toast('Hotspot settings saved')
  await wifi.load()
}
const resetName = guard(async () => {
  if (running.value && !(await confirmDialog('The hotspot is running: it restarts under its default name, and devices on it (this browser too, if it uses the hotspot) must join that network again.', { title: 'Reset the hotspot name', action: 'Reset' }))) return
  await post('/api/hotspot', { reset_ssid: true })
  form.ssid = ''
  toast('Hotspot name reset to the default')
  await wifi.load()
})
const start = guard(async () => {
  if (!(await confirmDialog('Start the setup hotspot now? The device leaves your Wi-Fi network.', { title: 'Start the setup hotspot', action: 'Start hotspot' }))) return
  await post('/api/hotspot/start')
  toast('Hotspot starting')
})
const stop = guard(async () => { await post('/api/hotspot/stop'); toast('Rejoining saved Wi-Fi…') })
</script>

<template>
  <div class="card" data-section="hotspot">
    <h2>Setup hotspot</h2>
    <p v-if="why" id="h-unavailable" class="banner warn">Not available: {{ why }}.</p>
    <p v-else class="muted small">Starts automatically when the device has no network for 2 minutes (or no network is configured). Join it with a phone: the setup page opens by itself. If it does not, open <code>http://tapkvm.setup</code> there.</p>
    <PageForm v-if="can('network.manage')" id="h-form" :submit="save" :check="check">
      <fieldset :disabled="!!why">
        <label class="label" for="h-ssid">Hotspot name (empty keeps the current one)</label>
        <div class="row"><input id="h-ssid" v-model="form.ssid" class="field flex-1" maxlength="32" name="hotspot_ssid" data-maxbytes="32" :placeholder="w?.hotspot_ssid" aria-describedby="h-bytes" v-bind="PLAIN"><button id="h-ssid-reset" class="btn btn-sm" type="button" @click="resetName">Reset to default</button></div>
        <label class="label" for="h-pass">New hotspot password (8 to 63 bytes, empty keeps the current one)</label>
        <input id="h-pass" v-model="form.password" class="field w-full" :type="shown ? 'text' : 'password'" maxlength="63" name="hotspot_psk" data-maxbytes="63" aria-describedby="h-bytes" autocomplete="new-password" data-lpignore="true" data-1p-ignore>
        <label class="label" for="h-pass2">Repeat password</label>
        <input id="h-pass2" v-model="form.again" class="field w-full" :type="shown ? 'text' : 'password'" maxlength="63" name="hotspot_psk2" data-maxbytes="63" data-no-value aria-describedby="h-bytes" autocomplete="new-password" data-lpignore="true" data-1p-ignore>
        <label class="check"><input v-model="shown" type="checkbox"> Show the passwords</label>
        <p id="h-bytes" class="muted small mt-1">The name: up to 32 bytes. The password: 8 to 63 bytes. Plain letters count 1, accented letters and emoji 2 to 4.</p>
        <div class="row mt-3"><button class="btn btn-primary" type="submit">Save</button><button id="h-start" class="btn" type="button" @click="start">Start now</button><button id="h-stop" class="btn" type="button" @click="stop">Stop &amp; rejoin Wi-Fi</button></div>
      </fieldset>
    </PageForm>
  </div>
</template>
