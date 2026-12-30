<script setup lang="ts">
import { computed } from 'vue'
import { guard } from '@/lib/guard'
import { type ToolName, toggleTool, toolButton } from '@/lib/tools'

const { name, after } = defineProps<{ name: ToolName; after?: () => unknown }>()
const b = computed(() => toolButton(name))
const toggle = guard(() => toggleTool(name, after))
</script>

<template>
  <button v-if="b.shown" class="btn btn-sm" :class="{ 'btn-primary': b.primary }" type="button" :disabled="b.disabled" @click="toggle">{{ b.text }}</button>
</template>
