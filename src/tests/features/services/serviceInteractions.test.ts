import { defineComponent, ref } from 'vue'
import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { App } from 'ant-design-vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import ServiceCreateDrawer from '@/features/services/components/ServiceCreateDrawer.vue'
import ServiceEditDrawer from '@/features/services/components/ServiceEditDrawer.vue'
import ServiceForm from '@/features/services/components/ServiceForm.vue'
import { useServiceDrawer } from '@/features/services/useServiceDrawer'
import CopyableDomain from '@/shared/ui/CopyableDomain.vue'
import ServiceConnection from '@/shared/ui/ServiceConnection.vue'
import { defaultServiceDraft } from '@/shared/domain/defaults'
import { useAppStore } from '@/stores/appStore'

describe('service editing and copying', () => {
  beforeEach(() => setActivePinia(createPinia()))
  afterEach(() => vi.restoreAllMocks())

  it('keeps local edits until confirmed, blocks duplicate confirmations, and releases the editor lock', async () => {
    const confirm = vi.fn()
    vi.spyOn(App, 'useApp').mockReturnValue({ modal: { confirm } } as unknown as ReturnType<typeof App.useApp>)
    const wrapper = mount(defineComponent({
      setup() {
        const open = ref(false)
        const dirty = ref(false)
        const drawer = useServiceDrawer(() => open.value, () => dirty.value, () => { open.value = false })
        return { open, dirty, ...drawer }
      },
      template: '<div />',
    }))
    wrapper.vm.open = true
    wrapper.vm.dirty = true
    await wrapper.vm.$nextTick()
    expect(useAppStore().serviceEditorOpen).toBe(true)
    wrapper.vm.requestClose()
    wrapper.vm.requestClose()
    expect(confirm).toHaveBeenCalledTimes(1)
    expect(wrapper.vm.open).toBe(true)
    confirm.mock.calls[0][0].onCancel()
    expect(wrapper.vm.open).toBe(true)
    wrapper.vm.requestClose()
    confirm.mock.calls[1][0].onOk()
    await wrapper.vm.$nextTick()
    expect(wrapper.vm.open).toBe(false)
    expect(useAppStore().serviceEditorOpen).toBe(false)
    wrapper.unmount()
  })

  it('reuses the domain IP, honors a manual IP and resets the port when the create drawer reopens', async () => {
    const store = useAppStore()
    store.initialized = store.statusReady = true
    store.currentProfile.services = [
      { ...defaultServiceDraft(), id: 'db', name: 'DB', domain: 'db.internal', localIp: '127.77.0.42' },
    ]
    const wrapper = mount(ServiceCreateDrawer, {
      props: { open: false },
      global: { stubs: { ADrawer: { template: '<div><slot /></div>' }, ServiceForm: true } },
    })
    await wrapper.setProps({ open: true })
    const model = wrapper.getComponent(ServiceForm).props('model')
    model.domain = 'DB.internal'
    model.localPort = 13306
    await wrapper.vm.$nextTick()
    expect(model.localIp).toBe('127.77.0.42')
    model.localIp = '127.77.0.99'
    model.domain = 'other.internal'
    await wrapper.vm.$nextTick()
    expect(model.localIp).toBe('127.77.0.99')
    await wrapper.setProps({ open: false })
    await wrapper.setProps({ open: true })
    expect(model.localPort).toBeNull()
    expect(model.localIp).toBe(store.nextServiceLocalIp())
    wrapper.unmount()
  })

  it('does not carry an override into a legacy service in the edit drawer', async () => {
    const store = useAppStore()
    store.initialized = store.statusReady = true
    const legacy = { ...defaultServiceDraft(), id: 'legacy' }
    delete legacy.localPort
    store.currentProfile.services = [{ ...defaultServiceDraft(), id: 'mapped', localPort: 13306 }, legacy]
    const wrapper = mount(ServiceEditDrawer, {
      props: { open: false, serviceId: 'mapped' },
      global: { stubs: { ADrawer: { template: '<div><slot /></div>' }, ServiceForm: true } },
    })
    await wrapper.setProps({ open: true })
    const model = wrapper.getComponent(ServiceForm).props('model')
    expect(model.localPort).toBe(13306)
    await wrapper.setProps({ serviceId: 'legacy' })
    expect(model.localPort).toBeNull()
    wrapper.unmount()
  })

  it('copies the client address with the mapped port and displays the remote port separately', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined)
    vi.stubGlobal('navigator', { clipboard: { writeText } })
    const service = { ...defaultServiceDraft(), domain: 'es.internal', port: 9200, localPort: 19200 }
    const wrapper = mount(ServiceConnection, { props: { service } })
    expect(wrapper.text()).toContain('远端端口 9200')
    await wrapper.get('button').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith('es.internal:19200')
    await wrapper.setProps({ service: { ...service, localPort: null } })
    expect(wrapper.get('button').text()).toBe('es.internal:9200')
    expect(wrapper.text()).not.toContain('远端端口')
    wrapper.unmount()
    vi.unstubAllGlobals()
  })

  it('copies the complete endpoint and retains the existing domain copy feedback', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined)
    vi.stubGlobal('navigator', { clipboard: { writeText } })
    const wrapper = mount(CopyableDomain, { props: { value: 'mysql.internal:3306', label: '连接地址' } })
    await wrapper.get('button').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenLastCalledWith('mysql.internal:3306')
    expect(useAppStore().message).toBe('已复制连接地址：mysql.internal:3306')
    await wrapper.setProps({ value: 'mysql.internal', label: '域名' })
    await wrapper.get('button').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenLastCalledWith('mysql.internal')
    expect(useAppStore().message).toBe('已复制域名：mysql.internal')
    wrapper.unmount()
    vi.unstubAllGlobals()
  })
})
