<script setup lang="ts">
import { shallowRef, watch } from 'vue'

/** A password that the box keeps but never sends back: empty keeps it, and a tick removes it. */
const { id, name, label, saved } = defineProps<{ id: string; name: string; label: string; saved: boolean }>()
const value = defineModel<string>({ required: true })
const clear = defineModel<boolean>('clear', { required: true })
const shown = shallowRef(false)
watch(() => saved, (s) => { if (!s) clear.value = false })
</script>

<template>
  <div>
    <label :for="id" class="label">{{ label }} <span v-if="saved" class="muted">(saved)</span></label>
    <input :id="id" v-model="value" class="field w-full" :name="name" :type="shown ? 'text' : 'password'" autocomplete="new-password" placeholder="empty keeps the saved one" data-lpignore="true" data-1p-ignore>
    <label class="check mt-1"><input v-model="shown" type="checkbox"> Show</label>
    <label v-if="saved" class="check mt-1"><input v-model="clear" type="checkbox" :name="`clear_${name}`"> Remove the saved password</label>
  </div>
</template>
