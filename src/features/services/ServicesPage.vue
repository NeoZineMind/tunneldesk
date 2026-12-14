<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import {
  DeleteOutlined,
  EditOutlined,
  ExportOutlined,
  ImportOutlined,
  MoreOutlined,
  PlusOutlined,
  RollbackOutlined,
  ReloadOutlined,
  SearchOutlined,
} from '@ant-design/icons-vue'
import PageHeader from '@/shared/ui/PageHeader.vue'
import EmptyState from '@/shared/ui/EmptyState.vue'
import { useAppStore } from '@/stores/appStore'
import type { ProfilesImportSession, TunnelMapping } from '@/shared/types'
import ConfigBackupsModal from './components/ConfigBackupsModal.vue'
import ProfileImportPreviewModal from './components/ProfileImportPreviewModal.vue'
import ServiceCreateDrawer from './components/ServiceCreateDrawer.vue'
import ServiceEditDrawer from './components/ServiceEditDrawer.vue'
import ServicesTable from './components/ServicesTable.vue'
import { normalizeRouteAction, omitRouteAction } from '@/shared/domain/routeAction'
import { connectionAddress, listenerAddress } from '@/shared/domain/serviceEndpoint'
import { displayServiceStatus } from '@/shared/domain/serviceStatus'

const store = useAppStore()
const route = useRoute()
const router = useRouter()
const createOpen = ref(false)
const copyFromId = ref<string | null>(null)

function openCreateService(sourceId: string | null = null) {
  if (!store.canEditServices) return
  copyFromId.value = sourceId
  createOpen.value = true
}
const editOpen = ref(false)
const serviceDrawerMode = ref<'view' | 'edit'>('edit')
const editingServiceId = ref<string | null>(null)
const profileCreateOpen = ref(false)
const profileName = ref('')
const profileRenameOpen = ref(false)
const profileRenameName = ref('')
const profileDeleteOpen = ref(false)
const importOpen = ref(false)
const backupsOpen = ref(false)
const reloadOpen = ref(false)
const importSession = ref<ProfilesImportSession | null>(null)
const searchText = ref('')
const groupFilter = ref('all')
const statusFilter = ref('all')
const tunnelFilter = ref<string>()
const portFilter = ref<number>()
const favoritesOnly = ref(false)
const selectedIds = ref<string[]>([])
const selecting = ref(false)
const batchOpen = ref(false)
const targetTunnel = ref<string>()
const changeGroup = ref(false)
const targetGroup = ref('')
const filterActive = computed(() => Boolean(searchText.value.trim() || tunnelFilter.value || portFilter.value != null ||
  favoritesOnly.value || groupFilter.value !== 'all' || statusFilter.value !== 'all'))
const tunnelOptions = computed(() => store.settings.tunnels.map((t) => ({ value: t.id, label: t.name })))

function resetFilters() {
  searchText.value = ''
  groupFilter.value = statusFilter.value = 'all'
  tunnelFilter.value = undefined
  portFilter.value = undefined
  favoritesOnly.value = false
}

function endSelection() {
  selectedIds.value = []
  selecting.value = false
  batchOpen.value = false
}

watch(() => store.currentProfile.id, () => { resetFilters(); endSelection() })
watch(() => store.status.running, (running) => { if (running) endSelection() })
watch(batchOpen, (open) => { store.serviceEditorOpen = open })
onBeforeUnmount(() => { if (batchOpen.value) store.serviceEditorOpen = false })

function editSelected() {
  targetTunnel.value = undefined
  changeGroup.value = false
  targetGroup.value = ''
  batchOpen.value = true
}

function applyBatch() {
  if (store.batchEditServices(selectedIds.value, targetTunnel.value, changeGroup.value ? targetGroup.value : undefined)) endSelection()
}

function setExpanded(expanded: boolean) {
  store.collapsedServiceGroups[store.currentProfile.id] = expanded ? [] : store.serviceGroups.map((group) => group.key)
}

const groupOptions = computed(() => [
  { value: 'all', label: '全部分组' },
  ...store.serviceGroupOptions.map((option) => ({ value: option.value, label: option.value })),
  { value: '__ungrouped', label: '未分组' },
])
const filteredServices = computed(() => {
  const keyword = searchText.value.trim().toLocaleLowerCase()
  return store.orderedCurrentServices.filter((service) => {
    if (favoritesOnly.value && !store.favorites.includes(service.id)) return false
    if (tunnelFilter.value && service.tunnelId !== tunnelFilter.value) return false
    if (portFilter.value != null && portFilter.value !== service.port && portFilter.value !== service.localPort) return false
    const groupMatches =
      groupFilter.value === 'all' ||
      (groupFilter.value === '__ungrouped' ? !service.group.trim() : service.group === groupFilter.value)
    const status = displayServiceStatus(service, store.status.running, store.status.services)
    const statusMatches =
      statusFilter.value === 'all' ||
      (statusFilter.value === 'enabled' && service.enabled) ||
      (statusFilter.value === 'disabled' && !service.enabled) ||
      (statusFilter.value === 'abnormal' && service.enabled && (['error', 'skipped'].includes(status.state) || (store.status.running && status.state === 'stopped'))) ||
      statusFilter.value === status.state
    const searchMatches =
      !keyword ||
      `${service.name} ${connectionAddress(service)} ${listenerAddress(service)} ${service.domain}:${service.port} ${service.remark}`.toLocaleLowerCase().includes(keyword)
    return groupMatches && statusMatches && searchMatches
  })
})

watch(filteredServices, (visible) => {
  const ids = new Set(visible.map((service) => service.id))
  selectedIds.value = selectedIds.value.filter((id) => ids.has(id))
  if (!selectedIds.value.length) batchOpen.value = false
})

onMounted(() => {
  void consumeRouteAction()
})

async function consumeRouteAction() {
  const action = normalizeRouteAction(route.query.action, ['import', 'create'] as const)
  if (route.query.action !== undefined) {
    await router.replace({ query: omitRouteAction(route.query) })
  }
  if (action === 'create') openCreateService()
  if (action === 'import') {
    await openImportPreview()
  }
}

type ProfileMenuClick = {
  key: string | number
}

function openCreateProfile() {
  profileName.value = `Profile ${store.profiles.profiles.length + 1}`
  profileCreateOpen.value = true
}

async function createProfile() {
  await store.runAfterUnsavedProfilesConfirm(async () => {
    if (await store.createProfile(profileName.value)) profileCreateOpen.value = false
  })
}

function openRenameProfile() {
  profileRenameName.value = store.currentProfile.name
  profileRenameOpen.value = true
}

async function renameProfile() {
  await store.runAfterUnsavedProfilesConfirm(async () => {
    if (await store.renameProfile(store.currentProfile.id, profileRenameName.value)) profileRenameOpen.value = false
  })
}

async function confirmDeleteProfile() {
  await store.runAfterUnsavedProfilesConfirm(async () => {
    if (await store.deleteProfile(store.currentProfile.id)) profileDeleteOpen.value = false
  })
}

function handleProfileAction(action: string) {
  if (action === 'reload') {
    if (store.canEditServices) reloadOpen.value = true
    return
  }
  if (action === 'create') {
    openCreateProfile()
    return
  }
  if (action === 'rename') {
    openRenameProfile()
    return
  }
  if (action === 'delete') {
    profileDeleteOpen.value = true
    return
  }
  if (action === 'import') {
    void openImportPreview()
    return
  }
  if (action === 'backups') {
    backupsOpen.value = true
    void store.refreshConfigBackups()
    return
  }
  if (action === 'export-current') {
    void store.exportCurrentProfile()
    return
  }
  if (action === 'export-all') {
    void store.exportAllProfiles()
  }
}

async function reloadConfig() {
  reloadOpen.value = false
  await store.reload()
}

function handleProfileMenuClick(event: ProfileMenuClick) {
  handleProfileAction(String(event.key))
}

function openViewService(serviceId: string) {
  editingServiceId.value = serviceId
  serviceDrawerMode.value = 'view'
  editOpen.value = true
}

function openEditService(serviceId: string) {
  if (!store.canEditServices) return
  editingServiceId.value = serviceId
  serviceDrawerMode.value = 'edit'
  editOpen.value = true
}

async function openImportPreview() {
  const session = await store.previewProfilesImport()
  if (!session) return
  importSession.value = session
  importOpen.value = true
}

async function updateImportMappings(tunnelMappings: TunnelMapping[]) {
  if (!importSession.value) return
  const session = await store.previewProfilesImport(importSession.value.path, tunnelMappings, true)
  if (session) {
    importSession.value = session
  }
}

async function applyProfilesImport() {
  if (!importSession.value) return
  const session = importSession.value
  await store.runAfterUnsavedProfilesConfirm(async () => {
    const result = await store.applyProfilesImport(session.path, session.tunnelMappings)
    if (!result) return
    importOpen.value = false
    importSession.value = null
  })
}
</script>

<template>
  <PageHeader title="服务" :description="`当前 Profile：${store.currentProfile.name}`">
    <template #actions>
      <div class="flex items-center gap-1">
        <a-dropdown trigger="click">
          <a-button class="w-9 px-0" :loading="store.loading" title="Profile 操作" aria-label="Profile 操作">
            <template #icon><MoreOutlined /></template>
          </a-button>
          <template #overlay>
            <a-menu @click="handleProfileMenuClick">
              <a-menu-item key="create" :disabled="!store.canEditServices">
                <template #icon><PlusOutlined /></template>
                新建
              </a-menu-item>
              <a-menu-item key="rename" :disabled="!store.canEditServices">
                <template #icon><EditOutlined /></template>
                重命名
              </a-menu-item>
              <a-menu-item key="delete" danger :disabled="!store.canEditServices || store.profiles.profiles.length <= 1">
                <template #icon><DeleteOutlined /></template>
                删除
              </a-menu-item>
              <a-menu-divider />
              <a-menu-item key="import" :disabled="!store.canEditServices">
                <template #icon><ImportOutlined /></template>
                导入
              </a-menu-item>
              <a-menu-item key="backups" :disabled="store.loading">
                <template #icon><RollbackOutlined /></template>
                配置备份
              </a-menu-item>
              <a-menu-item key="reload" :disabled="!store.canEditServices">
                <template #icon><ReloadOutlined /></template>
                重新加载配置
              </a-menu-item>
              <a-menu-item key="export-current" :disabled="store.loading">
                <template #icon><ExportOutlined /></template>
                导出当前
              </a-menu-item>
              <a-menu-item key="export-all" :disabled="store.loading">
                <template #icon><ExportOutlined /></template>
                导出全部
              </a-menu-item>
            </a-menu>
          </template>
        </a-dropdown>
      </div>
      <a-button :disabled="!store.canEditServices" @click="openCreateService()">
        <template #icon><PlusOutlined /></template>
        添加服务
      </a-button>
    </template>
  </PageHeader>

  <a-alert v-if="store.serviceEditDisabledReason" class="mb-4" type="info" show-icon :message="store.serviceEditDisabledReason" />
  <a-card :bordered="false" class="surface-card">
    <template #title>
      <div class="card-title">
        <span class="card-title-main">服务映射</span>
        <span class="card-title-meta">{{ store.currentProfile.services.length }} 个服务</span>
      </div>
    </template>
    <div v-if="store.currentProfile.services.length" class="grid gap-4">
      <div class="flex flex-wrap items-center gap-2 rounded-lg bg-[var(--panel-subtle)] p-3">
        <a-input v-model:value="searchText" allow-clear class="flex-1" style="min-width: 220px" placeholder="搜索名称、域名、IP、端口或备注">
          <template #prefix><SearchOutlined /></template>
        </a-input>
        <a-select v-model:value="groupFilter" class="w-[150px]" :options="groupOptions" />
        <a-select v-model:value="tunnelFilter" allow-clear placeholder="全部隧道" aria-label="筛选隧道" style="width: 148px" :options="tunnelOptions" />
        <a-input-number v-model:value="portFilter" :min="1" :max="65535" :controls="false" placeholder="端口" aria-label="筛选本地或远端端口" style="width: 85px" />
        <a-select v-model:value="statusFilter" class="w-[120px]">
          <a-select-option value="all">全部状态</a-select-option>
          <a-select-option value="enabled">已启用</a-select-option>
          <a-select-option value="disabled">未启用</a-select-option>
          <a-select-option value="healthy">可达</a-select-option>
          <a-select-option value="abnormal">仅看异常</a-select-option>
          <a-select-option value="skipped">已跳过</a-select-option>
          <a-select-option value="stopped">已停止</a-select-option>
        </a-select>
        <span class="text-xs text-[var(--text-muted)]">{{ filteredServices.length }} / {{ store.currentProfile.services.length }}</span>
      </div>
      <div class="flex flex-wrap items-center gap-2">
        <a-button size="small" :type="favoritesOnly ? 'primary' : 'default'" :aria-pressed="favoritesOnly" @click="favoritesOnly = !favoritesOnly">仅看收藏</a-button>
        <a-button v-if="filterActive" type="link" size="small" @click="resetFilters">重置筛选</a-button>
        <template v-else>
          <a-button type="text" size="small" @click="setExpanded(true)">全部展开</a-button>
          <a-button type="text" size="small" @click="setExpanded(false)">全部折叠</a-button>
        </template>
        <span class="flex-1" />
        <template v-if="selecting">
          <a-button type="link" size="small" @click="selectedIds = filteredServices.map((s) => s.id)">选中全部结果</a-button>
          <a-button size="small" :disabled="!selectedIds.length || !store.canEditServices" type="primary" @click="editSelected">批量修改 ({{ selectedIds.length }})</a-button>
          <a-button size="small" @click="endSelection">取消选择</a-button>
        </template>
        <a-button v-else-if="store.canEditServices" size="small" :disabled="!filteredServices.length" @click="selecting = true">批量选择</a-button>
      </div>
      <ServicesTable
        v-model:selected-ids="selectedIds" :selecting="selecting"
        v-if="filteredServices.length"
        :visible-service-ids="filteredServices.map((service) => service.id)"
        :filter-active="filterActive"
        @view="openViewService"
        @edit="openEditService"
        @duplicate="openCreateService"
      />
      <EmptyState v-else description="没有符合当前筛选条件的服务" />
    </div>
    <EmptyState v-else description="暂无服务配置">
      <template #actions>
        <a-button type="primary" :disabled="!store.canEditServices" @click="openCreateService()">
          <template #icon><PlusOutlined /></template>
          添加服务
        </a-button>
        <a-button :disabled="!store.canEditServices" @click="openImportPreview">
          <template #icon><ImportOutlined /></template>
          导入配置
        </a-button>
      </template>
    </EmptyState>
  </a-card>

  <a-modal v-model:open="batchOpen" :title="`批量修改 ${selectedIds.length} 个服务`" ok-text="应用到草稿" cancel-text="取消"
    :ok-button-props="{ disabled: !store.canEditServices || (!targetTunnel && !changeGroup) }" @ok="applyBatch">
    <a-form layout="vertical">
      <a-form-item label="所属隧道">
        <a-select v-model:value="targetTunnel" placeholder="保持原隧道" allow-clear :options="tunnelOptions" />
      </a-form-item>
      <a-checkbox v-model:checked="changeGroup">更改分组</a-checkbox>
      <a-auto-complete v-if="changeGroup" v-model:value="targetGroup" class="mt-2 w-full" :options="store.serviceGroupOptions" placeholder="留空移至未分组" />
      <p class="mt-4 text-xs text-[var(--text-muted)]">仅修改选中的服务，点击“保存配置”后生效。</p>
    </a-form>
  </a-modal>
  <ServiceCreateDrawer v-model:open="createOpen" :copy-from-id="copyFromId" />
  <ServiceEditDrawer v-model:open="editOpen" :service-id="editingServiceId" :mode="serviceDrawerMode" />
  <ConfigBackupsModal v-model:open="backupsOpen" />
  <a-modal v-model:open="reloadOpen" title="重新加载配置" ok-text="继续" cancel-text="取消" @ok="reloadConfig">
    <p>从磁盘重新读取所有配置，未保存的隧道修改将被替换。服务配置有未保存更改时，会继续询问保存或丢弃。</p>
    <p>如果只想更新运行信息，请使用总览中的“刷新状态”。</p>
  </a-modal>
  <a-modal
    v-model:open="profileCreateOpen"
    title="新建 Profile"
    ok-text="创建"
    cancel-text="取消"
    :confirm-loading="store.loading"
    @ok="createProfile"
  >
    <a-input v-model:value="profileName" placeholder="Profile 名称" @press-enter="createProfile" />
  </a-modal>
  <a-modal
    v-model:open="profileRenameOpen"
    title="重命名 Profile"
    ok-text="保存"
    cancel-text="取消"
    :confirm-loading="store.loading"
    @ok="renameProfile"
  >
    <a-input v-model:value="profileRenameName" placeholder="Profile 名称" @press-enter="renameProfile" />
  </a-modal>
  <a-modal
    v-model:open="profileDeleteOpen"
    title="删除 Profile"
    ok-text="删除"
    cancel-text="取消"
    :ok-button-props="{ danger: true }"
    :confirm-loading="store.loading"
    @ok="confirmDeleteProfile"
  >
    <p class="m-0">
      确定删除当前 Profile「{{ store.currentProfile.name }}」？
    </p>
  </a-modal>
  <ProfileImportPreviewModal
    v-model:open="importOpen"
    :session="importSession"
    @mapping-change="updateImportMappings"
    @apply="applyProfilesImport"
  />
</template>
