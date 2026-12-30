<script setup lang="ts">
import { onMounted, useTemplateRef } from 'vue'

defineOptions({ inheritAttrs: false })
const emit = defineEmits<{ close: [] }>()
const el = useTemplateRef<HTMLDialogElement>('el')
onMounted(() => el.value?.showModal())
</script>

<template>
  <dialog ref="el" v-bind="$attrs" @close="emit('close')"><slot :close="() => el?.close()" /></dialog>
</template>
