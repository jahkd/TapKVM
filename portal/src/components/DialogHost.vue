<script setup lang="ts">
import { openDialogs } from '@/lib/ask'
</script>

<template>
  <component :is="d.component" v-for="d in openDialogs" :key="d.id" v-bind="d.props" @done="d.done" @close="d.cancel" />
</template>
