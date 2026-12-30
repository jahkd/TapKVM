<script setup lang="ts">
import { onScopeDispose } from 'vue'
import { guard } from '@/lib/guard'
import { PINS_NOTE, powerAction } from '@/lib/power'

const { power } = defineProps<{ power: any }>()
const emit = defineEmits<{ changed: [] }>()
let timer = 0
onScopeDispose(() => clearTimeout(timer))
const why = (a: any) => (a.available ? undefined : power.pins_paused && a.id !== 'wake' ? PINS_NOTE : 'Not set up yet')
const press = guard(async (a: any) => {
  // The LED follows a moment later.
  if (await powerAction(a)) timer = window.setTimeout(() => emit('changed'), 1500)
})
</script>

<template>
  <button v-for="a in power.actions" :key="a.id" class="btn btn-sm" type="button" :disabled="!a.available" :title="why(a)" @click="press(a)">{{ a.label }}</button>
</template>
