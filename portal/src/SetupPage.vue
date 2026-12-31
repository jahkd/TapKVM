<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, reactive, shallowRef, useTemplateRef } from 'vue'
import ModalDialog from '@/components/ModalDialog.vue'
import PageForm from '@/components/PageForm.vue'
import ToastList from '@/components/ToastList.vue'
import { rawApi } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { PLAIN } from '@/lib/field'
import { strength } from '@/lib/signal'

/** The Wi-Fi setup page. Only a phone on the setup hotspot gets it, without a sign-in. */
const name = shallowRef('')
const networks = shallowRef<any[] | null>(null)
const note = shallowRef('Loading…')
const failed = shallowRef('')
const joining = shallowRef('')
const scanning = shallowRef(false)
const form = reactive({ open: false, ssid: '', password: '', picked: '' })
const shown = shallowRef(false)
const nameField = useTemplateRef<HTMLInputElement>('nameField')
const passField = useTemplateRef<HTMLInputElement>('passField')

async function pick(ssid: string) {
  Object.assign(form, { open: true, ssid, password: '', picked: ssid })
  await nextTick()
  ;(ssid ? passField : nameField).value?.focus()
}
onMounted(async () => {
  try {
    const s = await rawApi('/api/setup/status')
    name.value = s.server_name ?? ''
    failed.value = s.last_error ?? ''
    networks.value = s.networks ?? []
  } catch (e) {
    note.value = 'The networks could not be loaded. Press Rescan.'
    toast((e as Error).message, true)
  }
})
async function rescan() {
  scanning.value = true
  networks.value = null
  note.value = 'Scanning… The hotspot is off for a short time. If your phone disconnects, join the hotspot again.'
  try {
    networks.value = (await rawApi('/api/setup/scan', { body: {} })).networks ?? []
  } catch (e) {
    note.value = 'The scan gave no answer. Join the hotspot again, then load this page again.'
    toast(`${(e as Error).message}: rejoin the hotspot and reload this page.`, true)
  } finally {
    scanning.value = false
  }
}

// After Connect, the page asks for the state every 5 s. The hotspot is off while the box
// joins, so a request without an answer is not an error. When the join fails, the hotspot
// comes back with the reason, and the form shows again.
let timer: ReturnType<typeof setTimeout> | undefined
/** The join that the page follows. An answer that comes late, for an older one, changes nothing. */
let current = 0
const stop = () => { clearTimeout(timer); return ++current }
function follow() {
  const mine = stop()
  let away = false
  const look = async () => {
    const s = await rawApi('/api/setup/status').catch(() => null)
    if (mine !== current) return
    if (!s || s.connecting) away = true
    else if (away && s.mode === 'hotspot' && s.last_error) {
      failed.value = s.last_error
      networks.value = s.networks ?? []
      joining.value = ''
      return
    }
    timer = setTimeout(look, 5000)
  }
  timer = setTimeout(look, 5000)
}
onUnmounted(stop)
async function connect() {
  await rawApi('/api/setup/connect', { body: { ssid: form.ssid, password: form.password || null } })
  joining.value = form.ssid
  follow()
}
</script>

<template>
  <main class="mx-auto max-w-lg p-5">
    <div class="card">
      <h1>Wi-Fi setup</h1>
      <p id="srv" class="muted">Connect {{ name ? `"${name}"` : 'this TapKVM box' }} to your Wi-Fi network.</p>
      <div class="row"><h3 class="!my-2 flex-1">Networks</h3><button id="rescan" class="btn btn-sm" type="button" :disabled="scanning" @click="rescan">Rescan</button></div>
      <p class="muted small">Rescanning turns the hotspot off for about 10 s. Your phone may need to join it again.</p>
      <div id="nets">
        <button v-for="n in networks" :key="n.ssid" type="button" class="net w-full text-left" :class="{ sel: form.picked === n.ssid }" :aria-pressed="form.picked === n.ssid" @click="pick(n.ssid)"><span class="bars" role="img" :aria-label="`Signal ${strength(n.signal)} of 4`"><i v-for="i in 4" :key="i" :class="{ on: i <= strength(n.signal) }" /></span><span class="ssid">{{ n.ssid }}</span><span class="muted">{{ n.security }}</span></button>
        <p v-if="!networks?.length" class="muted">{{ networks ? 'No networks found. Try Rescan.' : note }}</p>
      </div>
      <PageForm v-if="form.open" v-show="!joining" id="f" v-slot="{ busy }" :submit="connect">
        <label class="label" for="ssid">Network</label>
        <input id="ssid" ref="nameField" v-model="form.ssid" class="field w-full" name="wifi_ssid" required data-check="ssid" aria-describedby="bytes" v-bind="PLAIN">
        <label class="label" for="pw">Password</label>
        <input id="pw" ref="passField" v-model="form.password" class="field w-full" name="wifi_psk" :type="shown ? 'text' : 'password'" data-check="psk" aria-describedby="bytes" placeholder="leave empty for an open network" autocomplete="new-password" data-lpignore="true" data-1p-ignore>
        <label class="check"><input v-model="shown" type="checkbox"> Show the password</label>
        <p id="bytes" class="muted small">The name: up to 32 bytes. The password: 8 to 63 bytes. Plain letters count 1, accented letters and emoji 2 to 4.</p>
        <p><button class="btn btn-primary" type="submit" :disabled="busy">Connect</button></p>
      </PageForm>
      <p><button id="manual" class="btn btn-sm" type="button" @click="pick('')">Network not listed? Enter it manually</button></p>
    </div>
    <div v-if="joining" id="done" class="card mt-4">
      <h2>Connecting…</h2>
      <p>The hotspot is turning off while the box joins <b>{{ joining }}</b>.</p>
      <ol class="list-decimal pl-5">
        <li>Reconnect your phone/computer to your normal Wi-Fi.</li>
        <li>Open <b>https://{{ name || 'tapkvm' }}</b> followed by your router's domain (often <b>.lan</b> or <b>.home</b>), or <b>https://{{ name || 'tapkvm' }}.local</b>, and sign in with your admin account. If neither name works, use the address your router shows for this device.</li>
      </ol>
      <p class="muted">If the password is wrong or the network is out of range, the hotspot comes back in about a minute. This page then shows the error.</p>
    </div>
  </main>
  <ModalDialog v-if="failed" v-slot="{ close }" aria-labelledby="failed-title" @close="failed = ''">
    <h2 id="failed-title">Could not join the network</h2>
    <p>{{ failed }}</p>
    <p class="muted">Check the name and password and try again.</p>
    <div class="row mt-4 justify-end"><button class="btn" type="button" @click="close">Close</button></div>
  </ModalDialog>
  <ToastList />
</template>
