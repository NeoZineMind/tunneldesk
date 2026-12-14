<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { CheckCircleOutlined, SaveOutlined } from '@ant-design/icons-vue'
import { open } from '@tauri-apps/plugin-dialog'
import { api } from '@/shared/api/tauri'
import { commandErrorMessage } from '@/shared/api/commandError'
import PasswordField from './PasswordField.vue'
import { portRule, requiredRule } from '@/shared/domain/validators'
import { useAppStore } from '@/stores/appStore'
import { usePasswordStore } from '@/stores/passwordStore'

const store = useAppStore()
const passwordStore = usePasswordStore()
const formRef = ref()
const passwordInput = ref('')
const hasPassphrase = ref(false)
const verifiedFingerprint = ref('')
let refreshId = 0

async function refreshPassphrase() {
  const id = ++refreshId
  hasPassphrase.value = false
  const tunnel = store.currentTunnel
  if (tunnel.ssh.authMethod !== 'privateKey') return
  const saved = await api.hasKeyPassphrase(tunnel.id).catch(() => false)
  if (id === refreshId) hasPassphrase.value = saved
}

async function chooseKey() {
  const tunnel = store.currentTunnel
  try {
    const path = await open({ title: '选择 SSH 私钥文件', multiple: false, directory: false })
    if (path && tunnel === store.currentTunnel) tunnel.ssh.identityFile = path
  } catch (error) {
    store.setMessage('error', commandErrorMessage(error))
  }
}

async function clearPassphrase() {
  const tunnelId = store.currentTunnel.id
  try {
    await api.clearKeyPassphrase(tunnelId)
    if (store.currentTunnel.id === tunnelId) {
      passwordInput.value = ''
      await refreshPassphrase()
    }
    store.setMessage('success', '已清除保存的私钥口令')
  } catch (error) {
    store.setMessage('error', commandErrorMessage(error))
  }
}

async function review() {
  const id = store.currentTunnel.id
  verifiedFingerprint.value = ''
  const key = await store.reviewHostKey()
  if (id === store.currentTunnel.id && !store.currentTunnelDirty) verifiedFingerprint.value = key ?? ''
}
const testFeedback = ref<{ type: 'success' | 'error'; text: string } | null>(null)

const hasSavedPassword = computed(() => passwordStore.hasPassword(store.currentTunnel.id))
const dirty = computed(() => store.currentTunnelDirty)

watch(
  [() => store.currentTunnel.id, () => store.currentTunnel.ssh.authMethod],
  () => {
    passwordInput.value = ''
    testFeedback.value = null
    verifiedFingerprint.value = ''
    void refreshPassphrase()
  },
  { immediate: true },
)

watch([() => store.currentTunnel.ssh.host, () => store.currentTunnel.ssh.port], () => {
  verifiedFingerprint.value = ''
  testFeedback.value = null
})

async function save() {
  await formRef.value?.validate()
  await store.saveTunnel(passwordInput.value)
  if (store.messageType === 'success') {
    passwordInput.value = ''
    void refreshPassphrase()
  }
}

async function test() {
  await formRef.value?.validate()
  await store.testTunnel(passwordInput.value)
  testFeedback.value = {
    type: store.messageType === 'success' ? 'success' : 'error',
    text: store.message || (store.messageType === 'success' ? 'SSH 连接成功' : 'SSH 连接失败'),
  }
  if (store.messageType === 'success') {
    passwordInput.value = ''
    void refreshPassphrase()
  }
}
</script>

<template>
  <a-card :bordered="false" class="surface-card tunnel-form-card">
    <template #title>
      <div class="card-title">
        <span class="card-title-main">隧道配置</span>
        <a-tag v-if="dirty" color="warning" class="m-0">有未保存更改</a-tag>
      </div>
    </template>
    <a-form ref="formRef" :disabled="store.loading" :model="store.currentTunnel" layout="vertical">
      <div class="grid grid-cols-1 gap-x-4 md:grid-cols-2">
        <a-form-item label="名称" name="name" :rules="[requiredRule('请填写隧道名称')]">
          <a-input v-model:value="store.currentTunnel.name" />
        </a-form-item>
        <a-form-item label="状态" name="enabled">
          <div class="flex min-h-9 items-center gap-2">
            <a-switch v-model:checked="store.currentTunnel.enabled" />
            <span class="text-xs text-[var(--text-muted)]">{{ store.currentTunnel.enabled ? '参与 Profile 启动' : '暂不启动' }}</span>
          </div>
        </a-form-item>
        <a-form-item label="认证方式" :name="['ssh', 'authMethod']">
          <a-select v-model:value="store.currentTunnel.ssh.authMethod">
            <a-select-option value="password">密码</a-select-option>
            <a-select-option value="privateKey">私钥</a-select-option>
            <a-select-option value="agent">ssh-agent</a-select-option>
          </a-select>
        </a-form-item>
        <a-form-item label="Host" :name="['ssh', 'host']" :rules="[requiredRule('请填写 SSH Host')]">
          <a-input v-model:value="store.currentTunnel.ssh.host" />
        </a-form-item>
        <a-form-item label="SSH Port" :name="['ssh', 'port']" :rules="[portRule()]">
          <a-input-number v-model:value="store.currentTunnel.ssh.port" class="w-full" :min="1" :max="65535" />
        </a-form-item>
        <a-form-item label="Username" :name="['ssh', 'username']" :rules="[requiredRule('请填写用户名')]">
          <a-input v-model:value="store.currentTunnel.ssh.username" />
        </a-form-item>
        <a-form-item v-if="store.currentTunnel.ssh.authMethod === 'password'" label="SSH 密码">
          <PasswordField
            v-model="passwordInput"
            :has-saved-password="hasSavedPassword"
            :loading="store.loading"
            @clear="store.clearTunnelPassword(store.currentTunnel.id)"
          />
        </a-form-item>
        <template v-if="store.currentTunnel.ssh.authMethod === 'privateKey'">
          <a-form-item label="SSH 私钥文件" :name="['ssh', 'identityFile']" :rules="[requiredRule('请选择私钥文件')]">
            <div class="flex gap-2">
              <a-input v-model:value="store.currentTunnel.ssh.identityFile" placeholder="私钥文件的绝对路径" />
              <a-button :disabled="store.loading" @click="chooseKey">选择文件</a-button>
            </div>
          </a-form-item>
          <a-form-item label="私钥口令" extra="未加密的私钥可留空。口令单独存入系统凭据库。">
            <div class="flex gap-2">
              <a-input-password v-model:value="passwordInput" autocomplete="new-password" :placeholder="hasPassphrase ? '已保存，留空保留原口令' : '可选'" />
              <a-button v-if="hasPassphrase" :disabled="store.loading" @click="clearPassphrase">清除口令</a-button>
            </div>
          </a-form-item>
        </template>
        <p v-if="store.currentTunnel.ssh.authMethod === 'agent'" class="text-sm text-[var(--text-muted)]">使用系统 OpenSSH Agent 中已加载的密钥。请先启动代理并加载密钥。</p>
      </div>
      <div class="mb-4 flex flex-wrap items-center justify-between gap-2 rounded-lg bg-[var(--panel-subtle)] p-3">
        <div class="min-w-0 flex-1">
          <div class="font-medium">SSH 主机指纹</div>
          <p class="mb-0 mt-1 break-all text-xs text-[var(--text-muted)]">{{ verifiedFingerprint || (store.status.running ? '请先停止服务再核对指纹。' : dirty ? '保存隧道后可核对服务器指纹。' : '首次连接需确认指纹。若指纹变化，请先联系管理员核实。') }}</p>
        </div>
        <a-button :disabled="dirty || store.loading || store.status.running || !store.currentTunnel.ssh.host" @click="review">核对指纹</a-button>
      </div>
      <a-alert
        v-if="testFeedback"
        class="mb-4"
        show-icon
        :type="testFeedback.type"
        :message="testFeedback.type === 'success' ? '连接测试通过' : '连接测试失败'"
        :description="testFeedback.text"
        closable
        @close="testFeedback = null"
      />
      <div class="tunnel-action-bar flex flex-wrap items-center justify-between gap-3 border-t border-[var(--line-soft)] bg-[var(--panel-bg)] pt-4">
        <span class="text-xs text-[var(--text-muted)]">隧道 ID：{{ store.currentTunnel.id }}</span>
        <div class="flex items-center gap-2">
          <a-button :loading="store.loading" @click="test">
            <template #icon><CheckCircleOutlined /></template>
            测试
          </a-button>
          <a-button type="primary" :loading="store.loading" :disabled="!dirty && !passwordInput" @click="save">
            <template #icon><SaveOutlined /></template>
            保存
          </a-button>
        </div>
      </div>
    </a-form>
  </a-card>
</template>

<style scoped>
.tunnel-form-card :deep(.ant-card-body) {
  padding-bottom: 0;
}

.tunnel-action-bar {
  position: sticky;
  z-index: 2;
  bottom: 0;
  margin: 0 -20px;
  padding: 14px 20px;
}
</style>
