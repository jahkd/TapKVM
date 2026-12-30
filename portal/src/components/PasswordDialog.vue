<script setup lang="ts">
import { reactive, shallowRef } from 'vue'
import { samePassword } from '@/lib/pure.js'
import { session } from '@/lib/session'
import AskDialog from './AskDialog.vue'

const { rule } = defineProps<{ rule: { label: string; minlength: number; maxlength: number } }>()
const emit = defineEmits<{ done: [v: { old: string; new: string; sign_out_apps: boolean }]; close: [] }>()
const v = reactive({ old: '', new: '', sign_out_apps: false })
const again = shallowRef('')
const shown = shallowRef(false)
const check = () => (samePassword(v.new, again.value) ? null : { name: 'new2', message: 'The two passwords do not match' })
</script>

<template>
  <AskDialog action="Change" :check="check" @done="emit('done', { ...v })" @close="emit('close')">
    <h2>Change your password</h2>
    <input type="text" name="username" autocomplete="username" :value="session.user" hidden readonly data-no-value>
    <label class="label" for="dlg-old">Current password</label>
    <input id="dlg-old" v-model="v.old" class="field w-full" name="old" :type="shown ? 'text' : 'password'" autocomplete="current-password" required>
    <label class="label" for="dlg-new">New password ({{ rule.label }})</label>
    <input id="dlg-new" v-model="v.new" class="field w-full" name="new" :type="shown ? 'text' : 'password'" autocomplete="new-password" :minlength="rule.minlength" :maxlength="rule.maxlength" required>
    <label class="label" for="dlg-new2">Repeat the new password</label>
    <input id="dlg-new2" v-model="again" class="field w-full" name="new2" :type="shown ? 'text' : 'password'" autocomplete="new-password" :minlength="rule.minlength" :maxlength="rule.maxlength" required>
    <label class="check mt-1"><input v-model="shown" type="checkbox"> Show the passwords</label>
    <label class="check mt-1"><input v-model="v.sign_out_apps" type="checkbox"> Also sign out my apps (they must sign in again)</label>
  </AskDialog>
</template>
