<script setup lang="ts">
import { connectionAddress, listenerPort } from '@/shared/domain/serviceEndpoint'
import type { ServiceConfig } from '@/shared/types'
import CopyableDomain from './CopyableDomain.vue'

defineProps<{ service: ServiceConfig }>()
</script>

<template>
  <CopyableDomain :value="connectionAddress(service)" label="连接地址" mono />
  <div v-if="listenerPort(service) !== service.port" class="text-xs text-[var(--text-muted)]">
    远端端口 {{ service.port }}
  </div>
</template>
