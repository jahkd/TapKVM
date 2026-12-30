<script setup lang="ts">
import { computed, reactive, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import { api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { PLAIN } from '@/lib/field'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { can } from '@/lib/session'
import { openTerminal } from '@/lib/terminal'

const serial = useLoad(() => api('/api/console'), { perm: 'settings.view' })
const c = serial.data
const form = reactive({ enabled: false, port: '', baud: 115200 })
watch(c, (v) => Object.assign(form, { enabled: v.enabled, port: v.port, baud: v.baud }))
const state = computed(() => (!c.value ? '…' : !c.value.enabled ? 'off' : c.value.in_use ? 'in use' : c.value.ready ? `on, ${c.value.port}` : 'not ready'))
async function save() {
  const port = form.port.trim()
  if (form.enabled && !(await confirmDialog(`Turn on the serial console on ${port}? Anyone with the serial-console permission can then use the source's text console from this page.`, { title: 'Turn on the serial console', action: 'Turn on' }))) return
  await post('/api/console', { enabled: form.enabled, port, baud: Number(form.baud) })
  toast('Serial console settings saved')
  await serial.load()
}
const open = guard(async () => { await openTerminal('console'); await serial.load() })
</script>

<template>
  <div v-if="serial.state.value !== 'denied'" class="card" data-section="console">
    <div class="row"><h2 class="!m-0">Serial console</h2><span class="flex-1" /><span id="con-chip" class="chip" :class="{ warn: c?.enabled }">{{ state }}</span></div>
    <HintText>The HDMI source's serial console (boot messages, login prompt) in this page. It works when the screen shows nothing.<template #more>For machines with a serial port: connect it to this board with a USB-serial cable or the board's UART pins (see the hardware guide). Needs the serial-console permission and your authenticator code. One person at a time can use it. Opening and closing are audited, but what is typed is not recorded.</template></HintText>
    <p v-if="serial.state.value === 'failed'" class="muted">{{ serial.error.value }}</p>
    <PageForm id="con-form" class="row mt-2 flex-wrap" :submit="save">
      <label class="flex items-center gap-2"><input id="con-on" v-model="form.enabled" type="checkbox"> Enabled</label>
      <label class="flex items-center gap-2">Port <input id="con-port" v-model="form.port" class="field w-56 font-mono" name="port" list="con-ports" placeholder="/dev/ttyUSB0" v-bind="PLAIN"></label>
      <datalist id="con-ports"><option v-for="p in c?.ports" :key="p" :value="p" /></datalist>
      <label class="flex items-center gap-2">Speed <select id="con-baud" v-model="form.baud" class="field" name="baud"><option v-for="b in c?.bauds" :key="b" :value="b">{{ b }}</option></select></label>
      <button v-if="can('security.manage')" class="btn btn-sm" type="submit" :disabled="!c">Save</button><span class="flex-1" />
      <button v-if="can('console.use')" id="con-open" class="btn btn-sm btn-primary" type="button" :disabled="!c?.ready" @click="open">Open console</button>
    </PageForm>
    <p v-if="c?.enabled && c.note" id="con-note" class="muted small mt-1">{{ c.note }}</p>
  </div>
</template>
