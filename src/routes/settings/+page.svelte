<script lang="ts">
  // 15-settings 设置页（稿图 docs/prototypes/15-settings.html）
  // 组1 含「检查更新」开关 + 手动检查入口（2026-10-19 更新链落地，推翻 10-18 的「砍开关」裁决）。
  // 保存语义（稿图 note7，对齐参考 NotifyPropertyChangedAndSave）：改动即时落盘 + 轻提示，页头无「保存」按钮。
  import { onMount, tick } from 'svelte'
  import { page } from '$app/state'
  import { resolve } from '$app/paths'
  import { t, i18n, setLocale, type Locale } from '$lib/i18n/i18n.svelte'
  import { LOCALES, LOCALE_LABELS } from '$lib/i18n/locale'
  import { navIntent } from '$lib/nav'
  import { theme, setArchiveTheme, ARCHIVE_THEMES, type ArchiveTheme } from '$lib/theme.svelte'
  import { isSoundEnabled, setSoundEnabled } from '$lib/sound'
  import { isReducedMotion, setReducedMotion } from '$lib/motion'
  import {
    phxSettings,
    phxServer,
    phxProfile,
    phxUpdate,
    phxAi,
    phxModClean,
    phxStash,
    type PhxModCleanData,
    type PhxCheckupReport,
    type PhxAiConfigView,
    type PhxIssueHandling,
    type PhxProfileMeta,
    type PhxServerRow,
    type PhxSettings
  } from '$lib/ipc'
  import { toast } from '$lib/toast.svelte'
  import PhxSwitch from '$lib/components/PhxSwitch.svelte'
  import PhxDropdown from '$lib/components/PhxDropdown.svelte'
  import PhxDialog from '$lib/components/PhxDialog.svelte'
  import { setIconsEnabled } from '$lib/icons.svelte'
  import {
    cloneSettings,
    createSettingsSaveController,
    keyHintFromKey,
    normalizeIssueHandling
  } from '$lib/settingsModel'

  let booting = $state(true)
  let loaded = $state(false)
  let resetOpen = $state(false)

  // —— 感官层偏好（localStorage 通道：phx.sound / phx.motion）——
  let soundOn = $state(isSoundEnabled())
  let motionOn = $state(isReducedMotion())
  $effect(() => setSoundEnabled(soundOn))
  $effect(() => setReducedMotion(motionOn))

  // —— 行为偏好（settings.json 通道，Rust 侧整对象写入；自动补全消费端已接入
  // 技能页读写链：load_skills 内存补视图，save_skills 写盘前补全落盘）——
  // 字段名对齐 Rust Settings 序列化（checkUpdates / autoAddMasterings / autoAddScavSkills），
  // 名字对不上会读到 undefined，Svelte 5 会因 bind 到 undefined 直接炸渲染。
  let checkUpdates = $state(true)
  let autoAddMasterings = $state(false)
  let autoAddScavSkills = $state(false)
  let showSponsor = $state(true)
  let itemIcons = $state(true)
  let festiveAvatars = $state(false)
  let issueHandling = $state<PhxIssueHandling>('ask')
  // 物品图标开关：即时生效，关掉后页面里的图位立刻回落成首字色块
  $effect(() => {
    if (!loaded) return
    setIconsEnabled(itemIcons)
  })

  // —— 服务器与账号（01 屏职责去重：此处只读展示 + 跳转）——
  let serverRow = $state<PhxServerRow | null>(null)
  let profileId = $state<string | null>(null)
  let profileMetas = $state<PhxProfileMeta[]>([])
  const serverText = $derived(serverRow ? serverRow.path : t('settings.noServer'))
  const accountText = $derived.by(() => {
    if (!profileId) return t('settings.noAccount')
    // 稿图形态：昵称 [存档文件名]；查不到昵称时回退存档 id
    const meta = profileMetas.find((p) => p.id === profileId)
    return `${meta ? meta.nickname : profileId} [${profileId}.json]`
  })

  onMount(async () => {
    // 体检自动提示点了「查看报告」会带一次性意图过来，落页即开报告
    if (navIntent.checkup) {
      navIntent.checkup = false
      void tick().then(() => openCheckup())
    }
    const [settingsRes, serverRes, pidRes, metasRes, aiRes] = await Promise.allSettled([
      phxSettings.get(),
      phxServer.current(),
      phxProfile.current(),
      phxProfile.list(),
      phxAi.getConfig()
    ])
    // 设置本体读取失败时绝不能拿默认值武装可编辑页面，否则下一次改动会覆盖磁盘真实配置。
    if (settingsRes.status === 'rejected') {
      toast.error(String(settingsRes.reason))
      return
    }
    const settings = settingsRes.value
    const aiCfg = aiRes.status === 'fulfilled' ? aiRes.value : null
    // 可持久化字段只以 settings.json 为基线；凭据视图单独合并，避免两个异步结果互相覆盖。
    ai = {
      ...cloneSettings(settings).ai,
      hasKey: aiCfg?.hasKey ?? false,
      keyHint: aiCfg?.keyHint ?? null
    }
    applyPersistedSettings(settings)
    if (serverRes.status === 'fulfilled') serverRow = serverRes.value
    if (pidRes.status === 'fulfilled') profileId = pidRes.value
    if (metasRes.status === 'fulfilled') profileMetas = metasRes.value
    await tick()
    saveController.reset(settings)
    loaded = true
    booting = false
    // mod 物品扫描是只读、可能扫大库，放后台跑，失败就静默留 null（按钮置灰）
    loadModClean()
  })

  // 语言下拉：由语种注册表生成，标签用各语种本族名，不随界面语言翻译
  const langOptions = LOCALES.map((code) => ({ value: code, label: LOCALE_LABELS[code] }))
  const issueOptions = $derived([
    { value: 'ask', label: t('settings.issue.ask') },
    { value: 'fix', label: t('settings.issue.fix') },
    { value: 'ignore', label: t('settings.issue.ignore') }
  ])

  function onLangChange(v: string): void {
    setLocale(v as Locale)
    toast.success(t('settings.toast.saved'))
  }

  function onArchiveTheme(id: ArchiveTheme): void {
    setArchiveTheme(id)
    toast.success(t('settings.toast.saved'))
  }

  function onIssueChange(v: string): void {
    issueHandling = v as PhxIssueHandling
  }

  // 手动检查更新：notAvailable / error 用 toast 提示；available 时 Rust 侧已自动开薄窗
  let checking = $state(false)
  /* dev-only 更新窗预览入口（正式构建静态剔除） */
  const devBuild = import.meta.env.DEV

  // —— AI 助手（稿图 30）：三件套+开关走 settings.json（ai 字段），密钥走凭据库独立通道 ——
  let ai = $state<PhxAiConfigView | null>(null)
  let aiKeyEditing = $state(false)
  let aiKeyInput = $state('')
  let aiSavingKey = $state(false)
  let aiClearingKey = $state(false)
  let aiTesting = $state(false)
  let aiTest = $state<{ ok: boolean; msg: string } | null>(null)
  let ollama = $state<{ ok: boolean; models: string[] } | null>(null)
  let savingEnabled = $state(true)

  function persistedSettings(): PhxSettings | null {
    const cfg = ai
    if (!cfg) return null
    // 只读会落盘的字段；hasKey/keyHint 只属于凭据视图，变化时不应触发 settings.json 保存。
    return {
      checkUpdates,
      autoAddMasterings,
      autoAddScavSkills,
      showSponsor,
      itemIcons,
      festiveAvatars,
      issueHandling: normalizeIssueHandling(issueHandling),
      ai: {
        enabled: cfg.enabled,
        provider: cfg.provider,
        baseUrl: cfg.baseUrl,
        model: cfg.model,
        pageEntries: cfg.pageEntries
      }
    }
  }

  function applyPersistedSettings(settings: PhxSettings): void {
    const next = cloneSettings(settings)
    checkUpdates = next.checkUpdates
    autoAddMasterings = next.autoAddMasterings
    autoAddScavSkills = next.autoAddScavSkills
    showSponsor = next.showSponsor
    itemIcons = next.itemIcons
    festiveAvatars = next.festiveAvatars
    issueHandling = next.issueHandling
    if (ai) {
      // 失败回滚只撤销可持久化草稿，保留刚更新的密钥提示状态。
      ai.enabled = next.ai.enabled
      ai.provider = next.ai.provider
      ai.baseUrl = next.ai.baseUrl
      ai.model = next.ai.model
      ai.pageEntries = next.ai.pageEntries
    } else {
      ai = { ...next.ai, hasKey: false, keyHint: null }
    }
  }

  const saveController = createSettingsSaveController({
    save: (settings) => phxSettings.set(settings),
    apply: applyPersistedSettings,
    onSaved: () => toast.success(t('settings.toast.saved')),
    onError: (error) => toast.error(String(error))
  })

  $effect(() => {
    if (!loaded || !savingEnabled) return
    const draft = persistedSettings()
    if (draft) saveController.requestSave(draft)
  })

  const aiProviderOptions = $derived([
    { value: 'deepseek', label: 'DeepSeek' },
    { value: 'glm', label: 'GLM' },
    { value: 'siliconflow', label: 'SiliconFlow' },
    { value: 'ollama', label: 'Ollama' },
    { value: 'custom', label: t('settings.ai.provider.custom') }
  ])
  const AI_PRESETS: Record<string, { baseUrl: string; model: string }> = {
    deepseek: { baseUrl: 'https://api.deepseek.com/v1', model: 'deepseek-chat' },
    glm: { baseUrl: 'https://open.bigmodel.cn/api/paas/v4', model: 'glm-4.5-flash' },
    siliconflow: { baseUrl: 'https://api.siliconflow.cn/v1', model: 'Qwen/Qwen3-8B' },
    ollama: { baseUrl: 'http://127.0.0.1:11434/v1', model: 'qwen3:8b' }
  }
  function onAiProviderChange(v: string): void {
    if (!ai) return
    if (ai.provider === v) return
    ai.provider = v
    const preset = AI_PRESETS[v]
    if (preset) {
      ai.baseUrl = preset.baseUrl
      ai.model = preset.model
    }
  }
  const aiProviderLabel = $derived(
    ai ? (aiProviderOptions.find((o) => o.value === ai?.provider)?.label ?? ai.provider) : ''
  )
  const aiStatus = $derived.by(() => {
    if (!ai) return { ok: false, label: t('settings.ai.status.loading') }
    if (!ai.enabled) return { ok: false, label: t('settings.ai.status.off') }
    if (ai.hasKey || ai.provider === 'ollama')
      return { ok: true, label: `${t('settings.ai.status.ready')} · ${aiProviderLabel}` }
    return { ok: false, label: t('settings.ai.status.unset') }
  })

  async function aiSaveKey(): Promise<void> {
    if (!aiKeyInput.trim() || aiSavingKey || aiClearingKey) return
    aiSavingKey = true
    try {
      const key = aiKeyInput.trim()
      await phxAi.setKey(key)
      aiKeyInput = ''
      aiKeyEditing = false
      if (ai) {
        ai.hasKey = true
        ai.keyHint = keyHintFromKey(key)
      }
      toast.success(t('settings.ai.key.saved'))
    } catch (e) {
      toast.error(String(e))
    } finally {
      aiSavingKey = false
    }
  }
  async function aiClearKeyFn(): Promise<void> {
    if (aiClearingKey || aiSavingKey) return
    aiClearingKey = true
    try {
      await phxAi.clearKey()
      if (ai) {
        ai.hasKey = false
        ai.keyHint = null
      }
    } catch (e) {
      toast.error(String(e))
    } finally {
      aiClearingKey = false
    }
  }
  async function aiTestRun(): Promise<void> {
    if (aiTesting) return
    aiTesting = true
    aiTest = null
    try {
      const saved = await saveController.flush(persistedSettings())
      if (!saved) return
      aiTest = { ok: true, msg: await phxAi.testConnection() }
    } catch (e) {
      aiTest = { ok: false, msg: String(e) }
    } finally {
      aiTesting = false
    }
  }
  async function ollamaDetect(): Promise<void> {
    const r = await phxAi.detectOllama().catch(() => null)
    ollama = r ? { ok: true, models: r } : { ok: false, models: [] }
  }

  function checkNow(): void {
    if (checking) return
    checking = true
    void phxUpdate
      .check(true)
      .then((s) => {
        if (s.phase === 'notAvailable') toast.success(t('update.noUpdate'))
        else if (s.phase === 'error') toast.error(t('update.checkFail'))
      })
      .catch(() => toast.error(t('update.checkFail')))
      .finally(() => (checking = false))
  }

  // 命令面板分组级定位（20 稿图场景 2）：/settings?group=<anchor> 滚到对应设置组。
  $effect(() => {
    const g = page.url.searchParams.get('group')
    void loaded
    if (g && loaded) {
      void tick().then(() => {
        document.querySelector(`[data-group="${g}"]`)?.scrollIntoView({ block: 'start' })
      })
    }
  })

  function openDataDir(): void {
    void phxSettings
      .openDataDir()
      .then(() => toast.success(t('settings.toast.opened')))
      .catch((e: unknown) => toast.error(String(e)))
  }

  async function doReset(): Promise<void> {
    if (!savingEnabled) return
    savingEnabled = false
    let resetDone = false
    try {
      await saveController.whenIdle()
      await phxSettings.reset()
      resetDone = true
      toast.success(t('settings.toast.restarting'))
      await phxSettings.restart()
    } catch (e) {
      if (resetDone) {
        // 文件已删除；重启失败也不能重新开放保存，否则当前草稿会立刻把旧设置写回来。
        toast.error(String(e))
      } else {
        savingEnabled = true
        toast.error(t('settings.toast.resetFailed'))
      }
    }
  }

  // —— 清理 mod 物品（存档引用了数据库里已不存在的 id）——
  let mc = $state<PhxModCleanData | null>(null)
  let mcOpen = $state(false)
  let mcBusy = $state(false)

  function loadModClean(): void {
    void phxModClean
      .scan()
      .then((d) => (mc = d))
      .catch(() => (mc = null))
  }

  function openModClean(): void {
    if (!mc || mc.total === 0) {
      toast.info(t('settings.modclean.none'))
      return
    }
    mcOpen = true
  }

  function doModClean(): void {
    if (mcBusy) return
    mcBusy = true
    void phxModClean
      .clean()
      .then((r) => {
        toast.success(t('settings.modclean.done', { n: r.removed }))
        if (r.backup) toast.info(t('settings.modclean.backup'))
        loadModClean()
      })
      .catch((e: unknown) => toast.error(String(e)))
      .finally(() => (mcBusy = false))
  }
  // —— 存档体检（只读）：不写盘、不备份，只把「游戏可能不认」的地方列出来 ——
  let ckOpen = $state(false)
  let ckBusy = $state(false)
  let ck = $state<PhxCheckupReport | null>(null)

  function openCheckup(): void {
    if (ckBusy) return
    ckBusy = true
    ck = null
    void phxProfile
      .current()
      .then((id) => {
        if (!id) {
          toast.info(t('settings.checkup.noProfile'))
          return null
        }
        return phxStash.checkup(id)
      })
      .then((r) => {
        if (!r) return
        ck = r
        ckOpen = true
      })
      .catch((e: unknown) => toast.error(String(e)))
      .finally(() => (ckBusy = false))
  }

</script>

<main class="page">
  <header class="main-head">
    <div>
      <h1 class="large-title">{t('nav.settings')}</h1>
      <p class="head-meta">{t('settings.headMeta')}</p>
    </div>
  </header>

  <div class="body">
    <div class="boot phx-boot" class:gone={!booting}>
      <div class="sgrid">
        <div class="scol">
          <section class="sgroup">
            <div class="sgroup-h"><i class="phx-sk gh-sk"></i></div>
            <div class="sgroup-sub"><i class="phx-sk gs-sk"></i></div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk dd-sk"></i>
            </div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk sw-sk"></i>
            </div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk sw-sk"></i>
            </div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk sw-sk"></i>
            </div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk sw-sk"></i>
            </div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk mbtn-sk"></i>
            </div>
          </section>
          <section class="sgroup">
            <div class="sgroup-h"><i class="phx-sk gh-sk"></i></div>
            <div class="sgroup-sub"><i class="phx-sk gs-sk"></i></div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sp-sk"></i></div>
              <i class="phx-sk mbtn-sk"></i>
            </div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sp-sk"></i></div>
              <i class="phx-sk mbtn-sk"></i>
            </div>
          </section>
        </div>
        <div class="scol">
          <section class="sgroup">
            <div class="sgroup-h"><i class="phx-sk gh-sk"></i></div>
            <div class="sgroup-sub"><i class="phx-sk gs-sk"></i></div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk sw-sk"></i>
            </div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk sw-sk"></i>
            </div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk dd-sk"></i>
            </div>
          </section>
          <section class="sgroup">
            <div class="sgroup-h"><i class="phx-sk gh-sk"></i></div>
            <div class="sgroup-sub"><i class="phx-sk gs-sk"></i></div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk mbtn-sk"></i>
            </div>
            <div class="srow">
              <div class="stext"><i class="phx-sk sl-sk"></i><i class="phx-sk sd-sk"></i></div>
              <i class="phx-sk mbtn-sk"></i>
            </div>
          </section>
        </div>
      </div>
    </div>
    {#if loaded}
      <div class="scroll phx-fade-in">
        <div class="sgrid">
        <div class="scol">
          <!-- 组 1 · 通用 -->
          <section class="sgroup" data-group="general">
            <div class="sgroup-h">{t('settings.group.general')}</div>
            <div class="sgroup-sub">{t('settings.group.general.sub')}</div>
            <div class="srow skin-row">
              <div class="stext">
                <div class="slabel">{t('settings.archTheme')}</div>
                <div class="sdesc">{t('settings.archTheme.desc')}</div>
              </div>
              <div class="skin-picker" role="radiogroup" aria-label={t('settings.archTheme')}>
                {#each ARCHIVE_THEMES as item (item.id)}
                  <button
                    type="button"
                    class="skin-choice"
                    class:on={theme.archive === item.id}
                    role="radio"
                    aria-checked={theme.archive === item.id}
                    data-skin-option={item.id}
                    onclick={() => onArchiveTheme(item.id)}
                  >
                    <span class="skin-preview" aria-hidden="true"><i></i><i></i><i></i></span>
                    <span>{item.label}</span>
                  </button>
                {/each}
              </div>
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.language')}</div>
                <div class="sdesc">{t('settings.language.desc')}</div>
              </div>
              <PhxDropdown value={i18n.locale} options={langOptions} onchange={onLangChange} />
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.sound')}</div>
                <div class="sdesc">{t('settings.sound.desc')}</div>
              </div>
              <PhxSwitch bind:checked={soundOn} label={t('settings.sound')} />
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.reducedMotion')}</div>
                <div class="sdesc">{t('settings.reducedMotion.desc')}</div>
              </div>
              <PhxSwitch bind:checked={motionOn} label={t('settings.reducedMotion')} />
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.checkUpdates')}</div>
                <div class="sdesc">{t('settings.checkUpdates.desc')}</div>
              </div>
              <PhxSwitch bind:checked={checkUpdates} label={t('settings.checkUpdates')} />
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.showSponsor')}</div>
                <div class="sdesc">{t('settings.showSponsor.desc')}</div>
              </div>
              <PhxSwitch bind:checked={showSponsor} label={t('settings.showSponsor')} />
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.itemIcons')}</div>
                <div class="sdesc">{t('settings.itemIcons.desc')}</div>
              </div>
              <PhxSwitch bind:checked={itemIcons} label={t('settings.itemIcons')} />
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.festiveAvatars')}</div>
                <div class="sdesc">{t('settings.festiveAvatars.desc')}</div>
              </div>
              <PhxSwitch bind:checked={festiveAvatars} label={t('settings.festiveAvatars')} />
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.checkNow')}</div>
                <div class="sdesc">{t('settings.checkNow.desc')}</div>
              </div>
              <button class="mbtn" type="button" disabled={checking} onclick={checkNow}>
                {checking ? t('update.checking') : t('settings.checkNow.btn')}
              </button>
            </div>
            {#if devBuild}
              <!-- 仅开发构建渲染（vite 生产构建静态剔除）：更新薄窗三态视觉调试入口 -->
              <div class="srow">
                <div class="stext">
                  <div class="slabel">更新窗预览（仅开发）</div>
                  <div class="sdesc">广播假状态并打开更新薄窗，逐态核对高度自适应；正式包无此项。</div>
                </div>
                <div class="dev-mock">
                  <button class="mbtn ghost" type="button" onclick={() => void phxUpdate.devMock('available')}>发现新版本</button>
                  <button class="mbtn ghost" type="button" onclick={() => void phxUpdate.devMock('downloading')}>下载中</button>
                  <button class="mbtn ghost" type="button" onclick={() => void phxUpdate.devMock('downloaded')}>待重启</button>
                </div>
              </div>
            {/if}
          </section>

          <!-- 组 1.5 · AI 助手（稿图 30）：三件套+开关走 settings 通道，密钥走凭据库，Ollama 本地免鉴权 -->
          <section class="sgroup" data-group="ai">
            <div class="sgroup-h">
              {t('settings.ai.group')}
              <span class="aitag" class:ok={aiStatus.ok}>{aiStatus.label}</span>
            </div>
            <div class="sgroup-sub">{t('settings.ai.group.sub')}</div>
            {#if ai}
              <div class="srow">
                <div class="stext">
                  <div class="slabel">{t('settings.ai.enable')}</div>
                  <div class="sdesc">{t('settings.ai.enable.desc')}</div>
                </div>
                <PhxSwitch bind:checked={ai.enabled} label={t('settings.ai.enable')} />
              </div>
              <div class="srow">
                <div class="stext">
                  <div class="slabel">{t('settings.ai.provider')}</div>
                  <div class="sdesc">{t('settings.ai.provider.desc')}</div>
                </div>
                <PhxDropdown value={ai.provider} options={aiProviderOptions} onchange={onAiProviderChange} />
              </div>
              {#if ai.provider !== 'ollama'}
                <div class="srow">
                  <div class="stext">
                    <div class="slabel">{t('settings.ai.baseurl')}</div>
                  </div>
                  <input
                    class="tinput"
                    value={ai.baseUrl}
                    onchange={(e) => ai && (ai.baseUrl = e.currentTarget.value)}
                    spellcheck="false"
                  />
                </div>
                <div class="srow">
                  <div class="stext">
                    <div class="slabel">{t('settings.ai.key')}</div>
                    <div class="sdesc">{t('settings.ai.key.desc')}</div>
                  </div>
                  {#if aiKeyEditing}
                    <div class="ai-inline">
                      <input
                        class="tinput"
                        type="password"
                        bind:value={aiKeyInput}
                        placeholder={t('settings.ai.key.placeholder')}
                      />
                      <button class="mbtn" type="button" disabled={aiSavingKey || aiClearingKey} onclick={aiSaveKey}>
                        {t('settings.ai.key.save')}
                      </button>
                      <button class="mbtn ghost" type="button" disabled={aiSavingKey} onclick={() => { aiKeyEditing = false; aiKeyInput = '' }}>
                        {t('settings.ai.key.cancel')}
                      </button>
                    </div>
                  {:else if ai.hasKey}
                    <div class="ai-inline">
                      <span class="tinput tinput-ro">•••••••• {ai.keyHint ?? ''}</span>
                      <button class="mbtn ghost" type="button" disabled={aiClearingKey} onclick={() => (aiKeyEditing = true)}>
                        {t('settings.ai.key.change')}
                      </button>
                      <button class="mbtn ghost" type="button" disabled={aiClearingKey || aiSavingKey} onclick={aiClearKeyFn}>
                        {t('settings.ai.key.clear')}
                      </button>
                    </div>
                  {:else}
                    <button class="mbtn" type="button" onclick={() => (aiKeyEditing = true)}>
                      {t('settings.ai.key.setup')}
                    </button>
                  {/if}
                </div>
              {:else}
                <div class="srow">
                  <div class="stext">
                    <div class="slabel">{t('settings.ai.ollama')}</div>
                    <div class="sdesc">{t('settings.ai.ollama.desc')}</div>
                  </div>
                  {#if ollama?.ok}
                    <span class="aitag ok">{t('settings.ai.ollama.found', { n: ollama.models.length })}</span>
                  {:else if ollama}
                    <span class="aitag err">{t('settings.ai.ollama.missing')}</span>
                  {:else}
                    <button class="mbtn" type="button" onclick={ollamaDetect}>
                      {t('settings.ai.ollama.check')}
                    </button>
                  {/if}
                </div>
              {/if}
              <div class="srow">
                <div class="stext">
                  <div class="slabel">{t('settings.ai.model')}</div>
                </div>
                <input
                  class="tinput"
                  value={ai.model}
                  onchange={(e) => ai && (ai.model = e.currentTarget.value)}
                  spellcheck="false"
                />
              </div>
              <div class="srow">
                <div class="stext">
                  <div class="slabel">{t('settings.ai.test')}</div>
                  <div class="sdesc">{t('settings.ai.test.desc')}</div>
                  {#if aiTest}
                    <div class="aitest" class:ok={aiTest.ok}>{aiTest.msg}</div>
                  {/if}
                </div>
                <button class="mbtn" type="button" disabled={aiTesting} onclick={aiTestRun}>
                  {aiTesting ? t('settings.ai.testing') : t('settings.ai.test.btn')}
                </button>
              </div>
              <div class="srow">
                <div class="stext">
                  <div class="slabel">{t('settings.ai.entries')}</div>
                  <div class="sdesc">{t('settings.ai.entries.desc')}</div>
                </div>
                <PhxSwitch bind:checked={ai.pageEntries} label={t('settings.ai.entries')} />
              </div>
              <div class="priv">
                <b>{t('settings.ai.privacy.label')}</b>{t('settings.ai.privacy')}
              </div>
            {/if}
          </section>

        </div>

        <div class="scol">
          <!-- 组 2 · 服务器与账号 -->
          <section class="sgroup" data-group="server">
            <div class="sgroup-h">{t('settings.group.server')}</div>
            <div class="sgroup-sub">{t('settings.group.server.sub')}</div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.serverDir')}</div>
                <div class="spath">{serverText}</div>
              </div>
              <a class="mbtn ghost" href={resolve('/server-select')}>{t('settings.changeServer')}</a>
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.account')}</div>
                <div class="spath">{accountText}</div>
              </div>
              <a class="mbtn ghost" href={resolve('/server-select')}>{t('settings.changeServer')}</a>
            </div>
          </section>
          <!-- 组 3 · 存档编辑行为 -->
          <section class="sgroup" data-group="behavior">
            <div class="sgroup-h">{t('settings.group.behavior')}</div>
            <div class="sgroup-sub">{t('settings.group.behavior.sub')}</div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.autoMasterings')}</div>
                <div class="sdesc">{t('settings.autoMasterings.desc')}</div>
              </div>
              <PhxSwitch bind:checked={autoAddMasterings} label={t('settings.autoMasterings')} />
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.autoScav')}</div>
                <div class="sdesc">{t('settings.autoScav.desc')}</div>
              </div>
              <PhxSwitch bind:checked={autoAddScavSkills} label={t('settings.autoScav')} />
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.issueHandling')}</div>
                <div class="sdesc">{t('settings.issueHandling.desc')}</div>
              </div>
              <PhxDropdown value={issueHandling} options={issueOptions} onchange={onIssueChange} />
            </div>
          </section>

          <!-- 组 4 · 维护 -->
          <section class="sgroup" data-group="maintenance">
            <div class="sgroup-h">{t('settings.group.maintenance')}</div>
            <div class="sgroup-sub">{t('settings.group.maintenance.sub')}</div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.openDataDir')}</div>
                <div class="sdesc">{t('settings.openDataDir.desc')}</div>
              </div>
              <button class="mbtn ghost" type="button" onclick={openDataDir}>
                {t('settings.btnOpen')}
              </button>
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('index.title')}</div>
                <div class="sdesc">{t('index.hint')}</div>
              </div>
              <a class="mbtn ghost" href={resolve('/index-report')}>{t('index.open')}</a>
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('psync.title')}</div>
                <div class="sdesc">{t('psync.hint')}</div>
              </div>
              <a class="mbtn ghost" href={resolve('/sync')}>{t('psync.open')}</a>
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('migrate.title')}</div>
                <div class="sdesc">{t('migrate.hint')}</div>
              </div>
              <a class="mbtn ghost" href={resolve('/migrate')}>{t('migrate.preview')}</a>
            </div>
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.resetSettings')}</div>
                <div class="sdesc">{t('settings.resetSettings.desc')}</div>
              </div>
              <button class="mbtn danger" type="button" onclick={() => (resetOpen = true)}>
                {t('settings.btnReset')}
              </button>
            </div>
            <!-- 清理 mod 物品：存档引用了数据库里已不存在的 id（参考编辑器同功能） -->
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.modclean')}</div>
                <div class="sdesc">
                  {#if mc}
                    {t('settings.modclean.desc', { n: mc.total })}
                  {:else}
                    {t('settings.modclean.scanning')}
                  {/if}
                </div>
              </div>
              <button
                class="mbtn ghost"
                type="button"
                onclick={() => void openModClean()}
                disabled={!mc || mc.total === 0}
              >
                {t('settings.modclean.btn')}
              </button>
            </div>
            <!-- 存档体检：只读检查，不写盘（0.4.0 语义层第一刀） -->
            <div class="srow">
              <div class="stext">
                <div class="slabel">{t('settings.checkup')}</div>
                <div class="sdesc">{t('settings.checkup.desc')}</div>
              </div>
              <button class="mbtn ghost" type="button" onclick={openCheckup} disabled={ckBusy}>
                {ckBusy ? t('settings.checkup.running') : t('settings.checkup.btn')}
              </button>
            </div>
          </section>

        </div>
      </div>
    </div>
  {/if}
  </div>
</main>

<PhxDialog
  bind:open={resetOpen}
  heading={t('settings.reset.title')}
  text={t('settings.reset.body')}
  confirmText={t('settings.reset.confirm')}
  danger
  onconfirm={doReset}
/>

<PhxDialog
  bind:open={mcOpen}
  heading={t('settings.modclean.dlgTitle')}
  text={t('settings.modclean.dlgText', { n: mc?.total ?? 0 })}
  confirmText={t('settings.modclean.confirm')}
  danger
  onconfirm={doModClean}
/>

<!-- 存档体检结果：只读报告，不改档。列表自己滚，遮罩点空白也能关 -->
{#if ckOpen && ck}
  <button
    class="ck-mask"
    type="button"
    aria-label={t('settings.checkup.close')}
    onclick={() => (ckOpen = false)}
  ></button>
  <div class="ck-card" role="dialog" aria-modal="true" aria-label={t('settings.checkup.title')}>
    <div class="ck-head">
      <div class="ck-title">{t('settings.checkup.title')}</div>
      <button
        class="ck-x"
        type="button"
        aria-label={t('settings.checkup.close')}
        onclick={() => (ckOpen = false)}>×</button
      >
    </div>
    <div class="ck-sum">
      {t('settings.checkup.summary', {
        items: ck.totalItems,
        boxes: ck.containers,
        bad: ck.errors,
        soft: ck.warns
      })}
    </div>
    {#if ck.issues.length === 0}
      <div class="ck-ok">{t('settings.checkup.clean')}</div>
    {:else}
      <div class="ck-list">
        {#each ck.issues as is (is.code + ':' + (is.itemId ?? '') + ':' + is.name)}
          <div class="ck-row" class:bad={is.severity === 'error'}>
            <div class="ck-who">
              <span class="ck-dot" class:bad={is.severity === 'error'}></span>
              <span class="ck-name">{is.name}</span>
            </div>
            <div class="ck-what">{is.detail}</div>
          </div>
        {/each}
      </div>
    {/if}
    <div class="ck-foot">
      <span class="ck-note">{t('settings.checkup.note')}</span>
      <button class="mbtn ghost" type="button" onclick={() => (ckOpen = false)}>
        {t('settings.checkup.close')}
      </button>
    </div>
  </div>
{/if}

<style>
  /* 容器三段式（对齐 health 等生产页惯例） */
  .page {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .main-head {
    padding: 24px 24px 0;
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: 0 24px 104px;
  }
  /* 加载态包装层：boot 覆盖层 + 内容同层交叉淡化 */
  .body {
    position: relative;
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .boot {
    padding: 0 24px 104px;
  }
  .boot .gh-sk {
    width: 96px;
    height: 15px;
    border-radius: 6px;
  }
  .boot .gs-sk {
    width: 140px;
    height: 12px;
    border-radius: 6px;
  }
  .boot .sl-sk {
    width: 45%;
    height: 13px;
    border-radius: 6px;
  }
  .boot .sd-sk,
  .boot .sp-sk {
    width: 70%;
    height: 12px;
    border-radius: 6px;
    margin-top: 3px;
  }
  .boot .sp-sk {
    width: 55%;
  }
  .boot .dd-sk {
    width: 190px;
    height: 30px;
    border-radius: 8px;
    flex: none;
  }
  .boot .sw-sk {
    width: 40px;
    height: 24px;
    border-radius: 12px;
    flex: none;
  }
  .boot .mbtn-sk {
    width: 64px;
    height: 26px;
    border-radius: 8px;
    flex: none;
  }
  .large-title {
    font-size: 34px;
    font-weight: 700;
    letter-spacing: -0.4px;
    line-height: 1.15;
  }
  .head-meta {
    font-size: 13px;
    color: var(--phx-text-2);
    margin-top: 6px;
  }
  /* 双列设置网格 */
  .sgrid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0 16px;
    align-items: start;
  }
  .scol {
    min-width: 0;
  }
  .sgroup {
    background: var(--phx-surface);
    border-radius: var(--phx-r-card);
    overflow: hidden;
    margin-top: 16px;
  }
  .sgroup-h {
    padding: 14px 18px 2px;
    font-size: 14.5px;
    font-weight: 700;
  }
  .sgroup-sub {
    padding: 0 18px 12px;
    font-size: 11.5px;
    color: var(--phx-text-3);
  }
  .srow {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 13px 18px;
  }
  .srow + .srow,
  .sgroup-sub + .srow {
    border-top: 0.5px solid var(--phx-sep);
  }
  .stext {
    flex: 1;
    min-width: 0;
  }
  .slabel {
    font-size: 13px;
    font-weight: 600;
  }
  .sdesc {
    font-size: 12px;
    color: var(--phx-text-2);
    margin-top: 3px;
    line-height: 1.5;
  }
  .spath {
    font-family: ui-monospace, Consolas, monospace;
    font-size: 12px;
    color: var(--phx-text-2);
    margin-top: 3px;
    overflow-wrap: anywhere;
  }
  /* 小按钮 */
  .mbtn {
    height: 26px;
    padding: 0 12px;
    border: none;
    border-radius: var(--phx-r-btn);
    cursor: pointer;
    font-size: 12px;
    font-weight: 600;
    background: var(--phx-accent-dim);
    color: var(--phx-accent);
    display: inline-flex;
    align-items: center;
    text-decoration: none;
    font-family: inherit;
  }
  .mbtn:hover {
    filter: brightness(1.15);
  }
  .mbtn.ghost {
    background: var(--phx-fill-tertiary);
    color: var(--phx-text);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep-strong);
  }
  .dev-mock {
    display: flex;
    gap: 8px;
    flex: none;
  }
  /* ===== AI 助手组（稿图 30） ===== */
  .aitag {
    font-size: 10.5px;
    font-weight: 700;
    padding: 2px 8px;
    border-radius: 5px;
    background: var(--phx-fill-quaternary);
    color: var(--phx-text-3);
  }
  .aitag.ok {
    background: var(--phx-accent-dim);
    color: var(--phx-accent);
  }
  .aitag.err {
    background: var(--phx-danger-bg);
    color: var(--phx-danger);
  }
  .tinput {
    height: 30px;
    padding: 0 10px;
    border: none;
    border-radius: 7px;
    background: var(--phx-fill-tertiary);
    color: var(--phx-text-2);
    font-size: 12px;
    font-family: var(--phx-font-mono);
    min-width: 0;
    outline: none;
  }
  .tinput:focus {
    box-shadow: inset 0 0 0 1px var(--phx-accent);
    color: var(--phx-text);
  }
  .tinput-ro {
    display: inline-flex;
    align-items: center;
    width: 150px;
    letter-spacing: 2px;
  }
  .ai-inline {
    display: flex;
    gap: 8px;
    align-items: center;
    flex: none;
  }
  .aitest {
    margin-top: 6px;
    font-size: 11.5px;
    color: var(--phx-danger);
    line-height: 1.6;
    word-break: break-all;
  }
  .aitest.ok {
    color: var(--phx-green);
  }
  .priv {
    margin: 4px 18px 16px;
    padding: 12px 14px;
    border-radius: 10px;
    background: var(--phx-warn-bg);
    box-shadow: inset 0 0 0 0.5px var(--phx-warn-bd);
    font-size: 12px;
    color: var(--phx-text-2);
    line-height: 1.7;
  }
  .priv b {
    color: var(--phx-warn);
    font-weight: 600;
    margin-right: 4px;
  }
  .mbtn.danger {
    background: transparent;
    color: var(--phx-text-3);
  }
  .mbtn.danger:hover {
    background: var(--phx-danger-bg);
    color: var(--phx-danger);
  }
  .mbtn:disabled {
    opacity: 0.5;
    cursor: default;
    pointer-events: none;
  }
  /* —— 存档体检结果卡（只读） —— */
  .ck-mask {
    position: fixed;
    inset: 0;
    z-index: var(--phx-z-modal);
    border: 0;
    padding: 0;
    background: rgba(0, 0, 0, 0.55);
    cursor: default;
  }
  .ck-card {
    position: fixed;
    z-index: var(--phx-z-modal);
    top: 50%;
    left: 50%;
    transform: translate(-50%, -50%);
    width: min(560px, calc(100vw - 48px));
    max-height: min(640px, calc(100vh - 96px));
    display: flex;
    flex-direction: column;
    background: var(--phx-surface-2);
    border-radius: var(--phx-r-card);
    box-shadow:
      0 16px 48px rgba(0, 0, 0, 0.5),
      0 0 0 0.5px var(--phx-sep-strong);
    padding: 16px;
  }
  .ck-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .ck-title {
    font-size: 15px;
    font-weight: 700;
    color: var(--phx-text);
  }
  .ck-x {
    width: 24px;
    height: 24px;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--phx-text-3);
    font-size: 16px;
    line-height: 1;
    cursor: pointer;
  }
  .ck-x:hover {
    background: var(--phx-sep);
    color: var(--phx-text);
  }
  .ck-sum {
    margin-top: 8px;
    font-size: 12px;
    line-height: 1.7;
    color: var(--phx-text-2);
  }
  .ck-ok {
    margin-top: 16px;
    padding: 14px;
    border-radius: 10px;
    background: var(--phx-surface);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep);
    font-size: 12.5px;
    line-height: 1.7;
    color: var(--phx-text-2);
  }
  .ck-list {
    margin-top: 12px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-right: 4px;
  }
  .ck-row {
    padding: 10px 12px;
    border-radius: 10px;
    background: var(--phx-surface);
    box-shadow: inset 0 0 0 0.5px var(--phx-sep);
  }
  .ck-row.bad {
    background: var(--phx-danger-bg);
    box-shadow: inset 0 0 0 0.5px color-mix(in srgb, var(--phx-danger) 32%, transparent);
  }
  .ck-who {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .ck-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    flex: none;
    background: var(--phx-warn);
  }
  .ck-dot.bad {
    background: var(--phx-danger);
  }
  .ck-name {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--phx-text);
  }
  .ck-what {
    margin-top: 4px;
    font-size: 12px;
    line-height: 1.7;
    color: var(--phx-text-2);
  }
  .ck-foot {
    margin-top: 12px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }
  .ck-note {
    font-size: 11.5px;
    color: var(--phx-text-3);
    line-height: 1.6;
  }
</style>
