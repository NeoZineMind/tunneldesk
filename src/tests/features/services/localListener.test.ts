import { flushPromises, mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { reactive } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import ServiceCreateDrawer from '@/features/services/components/ServiceCreateDrawer.vue'
import ServiceForm from '@/features/services/components/ServiceForm.vue'
import { api, type LocalListenerCheck } from '@/shared/api/tauri'
import { defaultServiceDraft, defaultSettings } from '@/shared/domain/defaults'
import { nextLocalIp } from '@/shared/domain/tunnelFactory'
import { parsePastedEndpoint } from '@/shared/domain/validators'
import { useAppStore } from '@/stores/appStore'

function draft() {
  return { ...defaultServiceDraft(), name: '生产数据库', domain: 'es.internal', port: 9200 }
}

function renderForm(services: ReturnType<typeof draft>[] = []) {
  const model = reactive(draft())
  const wrapper = mount(ServiceForm, {
    props: { model, tunnels: defaultSettings().tunnels, serviceGroupOptions: [], services },
  })
  return { model, wrapper }
}

describe('local port editor', () => {
  beforeEach(() => {
    setActivePinia(createPinia())
    vi.stubGlobal('matchMedia', vi.fn(() => ({
      matches: false, addListener: vi.fn(), removeListener: vi.fn(), addEventListener: vi.fn(), removeEventListener: vi.fn(),
    })))
    vi.stubGlobal('scrollTo', vi.fn())
    vi.spyOn(api, 'checkLocalListener').mockResolvedValue({ available: true, message: '当前可用', owners: [] })
    vi.spyOn(api, 'suggestLocalPort').mockResolvedValue(19200)
  })

  afterEach(() => {
    vi.useRealTimers()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  it('splits a pasted endpoint without overwriting a manual local port', async () => {
    const { model, wrapper } = renderForm()
    model.localPort = 19001
    await wrapper.get('input[id$="_domain"]').trigger('paste', {
      clipboardData: { getData: () => ' redis.internal:6379 ' },
    })
    expect(model).toMatchObject({ domain: 'redis.internal', port: 6379, localPort: 19001 })
    expect(wrapper.get('[aria-label="连接预览"]').text()).toContain('19001 → redis.internal:6379')
    for (const text of ['es:65536', 'es:0', 'es:1.2', 'es:abc', 'http://es:9200', 'user@es:9200', 'es:9200/path']) {
      expect(parsePastedEndpoint(text)).toBeUndefined()
    }
    wrapper.unmount()
  })

  it('resolves a shared domain first, then reserves a distinct port for that IP', async () => {
    const peer = { ...draft(), name: '原服务', id: 'first', domain: 'ES.internal', localIp: '127.77.0.66' }
    const { model, wrapper } = renderForm([peer, { ...peer, id: 'other', localPort: 13306 }])
    expect(wrapper.text()).toContain('使用 127.77.0.66')
    await expect(wrapper.vm.validate()).rejects.toThrow('本地监听地址')
    await wrapper.get('.listener-feedback button').trigger('click')
    expect(model.localIp).toBe(peer.localIp)
    expect(wrapper.text()).toContain('已由「原服务」使用')
    await expect(wrapper.vm.validate()).rejects.toThrow('本地监听地址')
    await wrapper.get('.allocate-port').trigger('click')
    await flushPromises()
    expect(api.suggestLocalPort).toHaveBeenCalledWith(peer.localIp, 9200, [9200, 13306])
    expect(model.localPort).toBe(19200)
    await wrapper.vm.validate()
    wrapper.unmount()
  })

  it('ignores stale port checks, shows the current owner and allows saving after an OS warning', async () => {
    vi.useFakeTimers()
    let finish!: (result: LocalListenerCheck) => void
    vi.mocked(api.checkLocalListener)
      .mockImplementationOnce(() => new Promise((resolve) => { finish = resolve }))
      .mockResolvedValueOnce({ available: false, message: '已被占用', owners: [{ pid: 42, processName: 'demo', address: '127.77.0.10:19200' }] })
    const { model, wrapper } = renderForm()
    await vi.advanceTimersByTimeAsync(400)
    model.localPort = 19100
    model.localPort = 19200
    await vi.advanceTimersByTimeAsync(400)
    expect(api.checkLocalListener).toHaveBeenCalledTimes(2)
    expect(api.checkLocalListener).toHaveBeenLastCalledWith('127.77.0.10', 19200)
    finish({ available: true, message: '过期结果', owners: [] })
    await vi.advanceTimersByTimeAsync(0)
    expect(wrapper.text()).toContain('demo (PID 42)')
    expect(wrapper.text()).not.toContain('过期结果')
    vi.useRealTimers()
    await wrapper.vm.validate()
    wrapper.unmount()
  })

  it('does not overwrite manual input when an earlier suggestion resolves', async () => {
    let finish!: (port: number) => void
    vi.mocked(api.suggestLocalPort).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve }))
    const { model, wrapper } = renderForm()
    await wrapper.get('.allocate-port').trigger('click')
    model.localPort = 22222
    finish(19200)
    await flushPromises()
    expect(model.localPort).toBe(22222)
    wrapper.unmount()
  })

  it('prepares a separate copy and appends it only after confirmation', async () => {
    const store = useAppStore()
    store.initialized = store.statusReady = true
    const source = { ...draft(), id: 'original', group: 'ES', remark: '测试', sortOrder: 10 }
    store.currentProfile.services = [source]
    const wrapper = mount(ServiceCreateDrawer, {
      props: { open: false, copyFromId: source.id },
      global: { stubs: { ADrawer: { template: '<section><slot/><slot name="footer"/></section>' } } },
    })
    await wrapper.setProps({ open: true })
    await flushPromises()
    expect(store.currentProfile.services).toHaveLength(1)
    expect(api.suggestLocalPort).toHaveBeenCalledWith(source.localIp, 9200, [9200])
    const model = wrapper.getComponent(ServiceForm).props('model')
    expect(model).toMatchObject({ ...source, name: '生产数据库 副本', sortOrder: 0, id: '', localPort: 19200 })
    await wrapper.get('.ant-btn-primary').trigger('click')
    await vi.waitFor(() => expect(store.currentProfile.services).toHaveLength(2))
    const [first, second] = store.currentProfile.services
    expect(first.localPort).toBeNull()
    expect(second.localPort).toBe(19200)
    expect(second.id).not.toBe(first.id)
    expect(second.sortOrder).toBeGreaterThan(first.sortOrder)
    expect(wrapper.emitted('update:open')).toEqual([[false]])
    wrapper.unmount()
  })

  it('continues allocating IPs after the first subnet and reuses freed addresses', () => {
    const busy = Array.from({ length: 240 }, (_, i) => ({ localIp: `127.77.0.${i + 10}` }))
    expect(nextLocalIp(busy)).toBe('127.77.1.10')
    busy.splice(4, 1)
    expect(nextLocalIp(busy)).toBe('127.77.0.14')
  })
})
