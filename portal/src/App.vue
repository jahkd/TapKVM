<script setup lang="ts">
import { onMounted, shallowRef } from 'vue'
import AppShell from '@/components/AppShell.vue'
import ConfirmHost from '@/components/ConfirmHost.vue'
import DialogHost from '@/components/DialogHost.vue'
import SignIn from '@/components/SignIn.vue'
import ToastList from '@/components/ToastList.vue'
import { rawApi } from '@/lib/api'
import { loginCode } from '@/lib/login-code'
import { fromApp } from '@/lib/pure.js'
import { applySession, session, startSession } from '@/lib/session'

const ready = shallowRef(false)
const linkError = shallowRef('')
// Only a TapKVM app can open this page again after the end of its session (D185).
const byApp = () => fromApp(document.cookie)
onMounted(async () => {
  try {
    if (loginCode) applySession({ ...await rawApi('/api/login/code', { method: 'POST', body: { code: loginCode } }), elevated_secs: 1200 })
    else applySession(await rawApi('/api/session'))
    startSession()
  } catch (e) {
    // Without a session, the sign-in shows. A link that does not work says why.
    if (loginCode) linkError.value = `Sign-in link: ${(e as Error).message}`
  }
  ready.value = true
})
</script>

<template>
  <template v-if="ready">
    <AppShell v-if="session.signedIn" :key="session.era" />
    <section v-else-if="byApp()" class="flex min-h-screen items-center justify-center p-4">
      <div class="card w-full max-w-sm"><h1>The admin page is closed</h1><p class="mt-2">To continue, open the admin page again from the TapKVM app.</p></div>
    </section>
    <SignIn v-else :problem="linkError" />
  </template>
  <DialogHost />
  <ConfirmHost />
  <ToastList />
</template>
