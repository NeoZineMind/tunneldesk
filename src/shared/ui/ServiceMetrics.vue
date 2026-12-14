<script setup lang="ts">
import { computed } from 'vue'
import type { ServiceStatus } from '@/shared/types'

const props = defineProps<{ status: ServiceStatus; compact?: boolean }>()
const metrics = computed(() => props.status.metrics)

function bytes(n: number) {
  if (n < 1024) return n + ' B'
  const power = Math.min(4, Math.floor(Math.log(n) / Math.log(1024)))
  return (n / 1024 ** power).toFixed(1) + ' ' + ['B', 'KiB', 'MiB', 'GiB', 'TiB'][power]
}

const details = computed(() => {
  const m = metrics.value
  if (!m?.checkedAt) return ''
  const checked = new Date(m.checkedAt).toLocaleString('zh-CN', { hour12: false })
  const failures = m.consecutiveFailures ? ` · 连续失败 ${m.consecutiveFailures} 次` : ''
  return `最近检测 ${checked} · ${m.latencyMs} ms · 活跃连接 ${m.activeConnections} · 上传 ${bytes(m.uploadedBytes)} · 下载 ${bytes(m.downloadedBytes)}${failures}`
})
</script>

<template>
  <div v-if="metrics?.checkedAt" class="mt-1 text-xs tabular-nums text-[var(--text-muted)]" :title="details">
    <template v-if="compact">{{ metrics.latencyMs }} ms · {{ metrics.activeConnections }} 连接</template>
    <template v-else>{{ details }}</template>
  </div>
</template>
