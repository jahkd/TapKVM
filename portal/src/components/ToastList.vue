<script setup lang="ts">
import { toasts } from '@/lib/dialogs'
</script>

<template>
  <TransitionGroup id="toasts" name="toast" tag="div">
    <div v-for="t in toasts" :key="t.id" class="toast" :class="{ err: t.err }" :role="t.err ? 'alert' : 'status'">{{ t.text }}</div>
  </TransitionGroup>
</template>
