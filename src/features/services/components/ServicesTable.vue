<script setup lang="ts">
import { computed, h, ref } from 'vue'
import { StarFilled, StarOutlined, EditOutlined, SyncOutlined, ExclamationCircleOutlined, DownOutlined, RightOutlined, HolderOutlined, MoreOutlined } from '@ant-design/icons-vue'
import { App, type TableColumnsType } from 'ant-design-vue'
import type { ServiceConfig } from '@/shared/types'
import ServiceMenu from './ServiceMenu.vue'
import CopyableDomain from '@/shared/ui/CopyableDomain.vue'
import ServiceMetrics from '@/shared/ui/ServiceMetrics.vue'
import { copyTextToClipboard } from '@/shared/domain/clipboard'
import { connectionAddress, listenerAddress } from '@/shared/domain/serviceEndpoint'
import StatusTag from '@/shared/ui/StatusTag.vue'
import { displayServiceStatus } from '@/shared/domain/serviceStatus'
import { useAppStore } from '@/stores/appStore'

const store = useAppStore()
const { modal } = App.useApp()
const draggingServiceId = ref<string | null>(null)
const dragOverServiceId = ref<string | null>(null)

interface ServicePointerEvent {
  button: number
  clientX: number
  clientY: number
  currentTarget: HTMLElement | null
  pointerId: number
  preventDefault: () => void
}

interface ServiceKeyboardEvent {
  key: string
  preventDefault: () => void
}

const draggingPointerId = ref<number | null>(null)

const props = defineProps<{
  visibleServiceIds?: string[]
  filterActive?: boolean
  selecting?: boolean
}>()

const selectedIds = defineModel<string[]>('selectedIds', { default: () => [] })
const contextService = ref<ServiceConfig>()
const favorites = computed(() => new Set(store.favorites))

function rowEvents(record: ServiceConfig) {
  return { onContextmenu: () => { contextService.value = record } }
}

function selectRow(id: string, checked: boolean) {
  const ids = new Set(selectedIds.value)
  if (checked) ids.add(id)
  else ids.delete(id)
  selectedIds.value = [...ids]
}

const visibleIdSet = computed(() => new Set(props.visibleServiceIds || store.orderedCurrentServices.map((service) => service.id)))
const visibleGroups = computed(() =>
  store.serviceGroups
    .map((group) => ({ ...group, services: group.services.filter((service) => visibleIdSet.value.has(service.id))
      .sort((a, b) => Number(favorites.value.has(b.id)) - Number(favorites.value.has(a.id))) }))
    .filter((group) => group.services.length),
)

const emit = defineEmits<{
  duplicate: [serviceId: string]
  view: [serviceId: string]
  edit: [serviceId: string]
}>()

const columns: TableColumnsType<ServiceConfig> = [
  { title: '服务名称', key: 'name', width: 195 },
  { title: '本地监听', key: 'listener', width: 180 },
  { title: '远端地址', key: 'address' },
  { title: '隧道', key: 'tunnelId', width: 108 },
  { title: '运行状态', key: 'state', width: 125 },
  { title: '操作', key: 'actions', width: 80, fixed: 'right' },
]

function isExpanded(key: string) {
  return props.filterActive || !(store.collapsedServiceGroups[store.currentProfile.id] || []).includes(key)
}

function statusFor(service: ServiceConfig) {
  return displayServiceStatus(service, store.status.running, store.status.services)
}

function beginPointerDrag(record: ServiceConfig, event: unknown) {
  if (!store.canEditServices) return
  const pointerEvent = event as ServicePointerEvent
  if (pointerEvent.button !== 0 || !pointerEvent.currentTarget) return
  pointerEvent.preventDefault()
  pointerEvent.currentTarget.setPointerCapture(pointerEvent.pointerId)
  draggingServiceId.value = record.id
  dragOverServiceId.value = null
  draggingPointerId.value = pointerEvent.pointerId
}

function updatePointerDrag(event: unknown) {
  const pointerEvent = event as ServicePointerEvent
  if (draggingPointerId.value !== pointerEvent.pointerId || !draggingServiceId.value) return
  pointerEvent.preventDefault()
  const targetId = serviceIdAtPoint(pointerEvent)
  dragOverServiceId.value = targetId && store.canReorderService(draggingServiceId.value, targetId) ? targetId : null
}

function endPointerDrag(event: unknown) {
  const pointerEvent = event as ServicePointerEvent
  if (draggingPointerId.value !== pointerEvent.pointerId) return
  const sourceId = draggingServiceId.value
  const targetId = dragOverServiceId.value || serviceIdAtPoint(pointerEvent)
  if (sourceId && targetId && store.canReorderService(sourceId, targetId)) {
    store.reorderService(sourceId, targetId, dropPlacement(targetId, pointerEvent.clientY))
  }
  if (pointerEvent.currentTarget?.hasPointerCapture(pointerEvent.pointerId)) {
    pointerEvent.currentTarget.releasePointerCapture(pointerEvent.pointerId)
  }
  clearPointerDrag()
}

function cancelPointerDrag(event: unknown) {
  const pointerEvent = event as ServicePointerEvent
  if (draggingPointerId.value !== pointerEvent.pointerId) return
  clearPointerDrag()
}

function clearPointerDrag() {
  draggingServiceId.value = null
  dragOverServiceId.value = null
  draggingPointerId.value = null
}

function serviceIdAtPoint(event: ServicePointerEvent) {
  const element = globalThis.document.elementFromPoint(event.clientX, event.clientY)
  const row = element?.closest<HTMLElement>('tr[data-row-key]')
  return row?.dataset.rowKey || null
}

function moveWithKeyboard(record: ServiceConfig, event: unknown) {
  const keyboardEvent = event as ServiceKeyboardEvent
  if (keyboardEvent.key !== 'ArrowUp' && keyboardEvent.key !== 'ArrowDown') return
  keyboardEvent.preventDefault()
  store.moveService(record.id, keyboardEvent.key === 'ArrowUp' ? -1 : 1)
}

function setEnabled(record: ServiceConfig, checked: boolean) {
  store.updateService(record.id, { ...record, enabled: checked })
}

async function handleRowAction(action: string, record: ServiceConfig) {
  if (action === 'view') return emit('view', record.id)
  if (action === 'favorite') return store.toggleFavorite(record.id)
  if (action === 'test') return store.checkService(record.id)
  if (action === 'retry') return store.retrySkippedServices()
  const values: Record<string, string> = {
    connection: connectionAddress(record), listener: listenerAddress(record),
    ip: record.localIp, remote: `${record.domain}:${record.port}`,
  }
  if (values[action]) {
    const copied = await copyTextToClipboard(values[action])
    store.setMessage(copied ? 'success' : 'error', copied ? `已复制 ${values[action]}` : '复制失败')
    return
  }
  if (!store.canEditServices) return
  if (action === 'edit') return emit('edit', record.id)
  if (action === 'duplicate') {
    emit('duplicate', record.id)
    return
  }
  if (action === 'delete') {
    modal.confirm({
      title: '删除服务？',
      content: `确定删除「${record.name}」？保存服务配置后生效。`,
      icon: h(ExclamationCircleOutlined),
      okText: '删除',
      cancelText: '取消',
      okButtonProps: { danger: true },
      onOk: () => store.removeService(record.id),
    })
  }
}

function rowClassName(record: ServiceConfig) {
  return [
    'service-row',
    draggingServiceId.value === record.id ? 'service-row-dragging' : '',
    dragOverServiceId.value === record.id ? 'service-row-drop-target' : '',
  ].filter(Boolean).join(' ')
}

function dropPlacement(targetId: string, clientY: number) {
  const row = Array.from(globalThis.document.querySelectorAll<HTMLElement>('tr[data-row-key]'))
    .find((element) => element.dataset.rowKey === targetId)
  if (!row) return 'before'
  const rect = row.getBoundingClientRect()
  return clientY > rect.top + rect.height / 2 ? 'after' : 'before'
}
</script>

<template>
  <div class="grid min-w-0 gap-4">
    <section v-for="group in visibleGroups" :key="group.key" class="min-w-0">
      <button type="button" class="group-heading" :aria-expanded="Boolean(isExpanded(group.key))" :disabled="filterActive" @click="store.toggleServiceGroup(group.key)">
        <DownOutlined v-if="isExpanded(group.key)" /><RightOutlined v-else />
        <span class="min-w-0 flex-1 truncate text-left font-medium">{{ group.label }}</span>
        <span class="text-xs text-[var(--text-muted)]">{{ group.services.length }} / {{ store.serviceGroups.find((item) => item.key === group.key)?.services.length }} 个服务</span>
      </button>
      <a-dropdown v-if="isExpanded(group.key)" :trigger="['contextmenu']">
        <div @contextmenu="(event) => { if (!(event.target as HTMLElement)?.closest('tr[data-row-key]')) event.stopPropagation() }">
          <a-table
            :custom-row="rowEvents" size="small" row-key="id" table-layout="fixed"
            :columns="columns" :data-source="group.services" :pagination="false" :scroll="{ x: 850 }" :row-class-name="rowClassName"
          >
            <template #bodyCell="{ column, record }">
              <template v-if="column.key === 'name'">
                <div class="flex min-w-0 items-center gap-2">
                  <a-checkbox v-if="selecting" :checked="selectedIds.includes(record.id)" :aria-label="`选择 ${record.name}`" @change="(e) => selectRow(record.id, e.target.checked)" />
                  <a-tooltip v-else :title="store.serviceEditDisabledReason || '拖动排序，方向键调整顺序'">
                    <span
                      class="service-drag-handle" role="button" :tabindex="store.canEditServices ? 0 : -1" :aria-disabled="!store.canEditServices"
                      :aria-label="`拖动 ${(record as ServiceConfig).name} 排序`"
                      @pointerdown="beginPointerDrag(record as ServiceConfig, $event)" @pointermove="updatePointerDrag" @pointerup="endPointerDrag" @pointercancel="cancelPointerDrag"
                      @keydown="moveWithKeyboard(record as ServiceConfig, $event)"
                    ><HolderOutlined /></span>
                  </a-tooltip>
                  <a-tooltip :title="store.serviceEditDisabledReason || '配置启用状态，保存配置后生效'">
                    <a-switch size="small" :checked="record.enabled" :disabled="!store.canEditServices" :aria-label="`${record.name}配置启用状态`" @change="(checked) => setEnabled(record as ServiceConfig, Boolean(checked))" />
                  </a-tooltip>
                  <button type="button" class="favorite" :class="{ pinned: favorites.has(record.id) }" :aria-pressed="favorites.has(record.id)"
                    :aria-label="`${favorites.has(record.id) ? '取消收藏' : '收藏'} ${record.name}`" @click="store.toggleFavorite(record.id)">
                    <StarFilled v-if="favorites.has(record.id)" /><StarOutlined v-else />
                  </button>
                  <div class="min-w-0">
                    <button type="button" class="service-name" :title="record.name" @click="$emit('view', record.id)">{{ record.name }}</button>
                  </div>
                </div>
              </template>
              <template v-else-if="column.key === 'listener'">
                <CopyableDomain class="listener-value" :value="listenerAddress(record as ServiceConfig)" label="本地监听地址" mono />
              </template>
              <template v-else-if="column.key === 'address'">
                <a-tooltip :title="`远端 ${record.domain}:${record.port} · 客户端 ${connectionAddress(record as ServiceConfig)}`">
                  <div class="mono flex min-w-0">
                    <span class="truncate">{{ record.domain }}</span><span class="shrink-0">:{{ record.port }}</span>
                  </div>
                </a-tooltip>
                <button type="button" class="copy-client" :title="connectionAddress(record as ServiceConfig)" @click="handleRowAction('connection', record as ServiceConfig)">
                  复制连接地址
                  <span v-if="record.localPort && record.localPort !== record.port"> · {{ record.localPort }}</span>
                </button>
              </template>
              <template v-else-if="column.key === 'tunnelId'">
                <span class="block truncate" :title="store.tunnelName(record.tunnelId)">{{ store.tunnelName(record.tunnelId) }}</span>
              </template>
              <template v-else-if="column.key === 'state'">
                <a-tooltip :title="statusFor(record as ServiceConfig).message"><StatusTag :state="statusFor(record as ServiceConfig).state" /></a-tooltip>
                <ServiceMetrics compact :status="statusFor(record as ServiceConfig)" />
              </template>
              <template v-else-if="column.key === 'actions'">
                <div class="flex">
                  <a-tooltip v-if="store.status.running && record.enabled" :title="statusFor(record as ServiceConfig).state === 'skipped' ? '重试所有已跳过服务' : '重新检测'">
                    <a-button type="text" size="small" aria-label="重新检测" :loading="store.checkingServiceIds.includes(record.id)" :disabled="store.loading"
                      @click="handleRowAction(statusFor(record as ServiceConfig).state === 'skipped' ? 'retry' : 'test', record as ServiceConfig)"><template #icon><SyncOutlined /></template></a-button>
                  </a-tooltip>
                  <a-tooltip v-else :title="store.serviceEditDisabledReason || '编辑'">
                    <a-button type="text" size="small" aria-label="编辑服务" :disabled="!store.canEditServices" @click="$emit('edit', record.id)"><template #icon><EditOutlined /></template></a-button>
                  </a-tooltip>
                  <a-dropdown :trigger="['click']">
                    <a-button type="text" size="small" aria-label="更多操作"><template #icon><MoreOutlined /></template></a-button>
                    <template #overlay>
                      <ServiceMenu :service="record as ServiceConfig" @select="handleRowAction" />
                    </template>
                  </a-dropdown>
                </div>
              </template>
            </template>
          </a-table>
        </div>
        <template #overlay>
          <ServiceMenu v-if="contextService" :service="contextService" @select="handleRowAction" />
        </template>
      </a-dropdown>
    </section>
  </div>
</template>

<style scoped>
.group-heading { display: flex; width: 100%; align-items: center; gap: 8px; padding: 10px 4px; border: 0; border-bottom: 1px solid var(--line-soft); color: var(--text-primary); background: transparent; cursor: pointer; }
.service-name { display: block; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; border: 0; padding: 0; background: transparent; color: var(--text-primary); cursor: pointer; text-align: left; }
.service-name:hover { color: #1677ff; }
.listener-value { font-size: 12px; font-variant-numeric: tabular-nums; }
.favorite, .copy-client { padding: 0; border: 0; cursor: pointer; background: transparent; color: var(--text-muted); }
.favorite.pinned, .favorite:hover { color: #df9412; }
.copy-client { font-size: 12px; color: #3984e8; }
.copy-client:hover { text-decoration: underline; }
.service-drag-handle[aria-disabled="true"] { opacity: .4; cursor: default; }

.service-drag-handle {
  display: inline-flex;
  width: 24px;
  height: 28px;
  flex: 0 0 auto;
  color: var(--text-muted);
  cursor: grab;
  align-items: center;
  justify-content: center;
  border-radius: 5px;
  font-size: 15px;
  touch-action: none;
  user-select: none;
}

.service-drag-handle:hover,
.service-drag-handle:focus-visible {
  color: #2563eb;
  background: rgba(37, 99, 235, 0.08);
  outline: none;
}

.service-drag-handle:active {
  cursor: grabbing;
}

:deep(.service-row) {
  cursor: default;
}

:deep(.service-row-dragging) {
  opacity: 0.45;
}

:deep(.service-row-drop-target td) {
  background: rgba(22, 119, 255, 0.08) !important;
}
</style>
