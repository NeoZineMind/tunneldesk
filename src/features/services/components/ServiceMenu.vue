<script setup lang="ts">
import { useAppStore } from '@/stores/appStore'
import type { ServiceConfig } from '@/shared/types'
import { displayServiceStatus } from '@/shared/domain/serviceStatus'

const props = defineProps<{ service: ServiceConfig }>()
const emit = defineEmits<{ select: [action: string, record: ServiceConfig] }>()
const store = useAppStore()
</script>

<template>
  <a-menu @click="(event) => emit('select', String(event.key), props.service)">
    <a-menu-item key="view">查看服务</a-menu-item>
    <a-menu-item key="favorite">{{ store.favorites.includes(service.id) ? '取消收藏' : '收藏并置顶' }}</a-menu-item>
    <a-menu-item key="connection">复制连接地址</a-menu-item>
    <a-menu-item key="listener">复制本地监听地址</a-menu-item>
    <a-menu-item key="ip">复制本地 IP</a-menu-item>
    <a-menu-item key="remote">复制远端地址</a-menu-item>
    <a-menu-divider />
    <a-menu-item v-if="displayServiceStatus(service, store.status.running, store.status.services).state === 'skipped'" key="retry" :disabled="store.loading">重试所有已跳过服务</a-menu-item>
    <a-menu-item v-else key="test" :disabled="!store.status.running || !service.enabled || store.checkingServiceIds.includes(service.id)">测试连接</a-menu-item>
    <a-menu-item key="edit" :disabled="!store.canEditServices">编辑服务</a-menu-item>
    <a-menu-item key="duplicate" :disabled="!store.canEditServices">复制为新服务</a-menu-item>
    <a-menu-item key="delete" danger :disabled="!store.canEditServices">删除服务</a-menu-item>
  </a-menu>
</template>
