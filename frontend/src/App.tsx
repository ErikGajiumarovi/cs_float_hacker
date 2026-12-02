import { FormEvent, useEffect, useMemo, useRef, useState } from 'react'
import { openUrl } from '@tauri-apps/plugin-opener'
import { backend, isTauri } from './backend'
import { AppUpdate, checkForUpdate } from './updates'
import { TargetSearch } from './TargetSearch'

type Rarity = 'consumer' | 'industrial' | 'mil_spec' | 'restricted' | 'classified' | 'covert' | 'extraordinary'

type Skin = {
  id: string
  name: string
  collection_id: string
  collection_name: string
  rarity: Rarity
  min_float: number
  max_float: number
  stattrak_supported: boolean
}

type Float32 = { value: number; bits: number; display: string }
type Wear = { name: string; distance_to_nearest_boundary: Float32; nearest_boundary: Float32; near_boundary: boolean }
type Outcome = {
  skin_id: string
  skin_name: string
  collection_name: string
  probability: number
  probability_percent: string
  predicted_float: Float32
  wear: Wear
}

type Catalog = {
  schema_version: string
  source: { name: string; url: string; license: string; retrieved_at: string; note: string }
  skins: Skin[]
  listing_count: number
  limitations: string[]
}

type PlannedInput = {
  slot: number
  listing_id: string | null
  source: string
  skin_id: string
  skin_name: string
  float_value: Float32
  adjusted_float: Float32
  price_cents: number | null
  market_url: string | null
  inspect_link: string | null
  owned: boolean
}

type MarketStatus = 'live' | 'disabled' | 'consent_required' | 'unavailable' | 'insufficient'

const marketExplanation: Record<MarketStatus, string> = {
  live: 'Цены выбранных лотов Steam Market включают комиссию.',
  disabled: 'Steam Market выключен. Для недостающих предметов указаны расчётные float.',
  consent_required: 'Чтобы увидеть цены, подтвердите доступ к Steam Market и повторите подбор.',
  unavailable: 'Не удалось получить лоты из Steam Market. Для недостающих предметов указаны расчётные float.',
  insufficient: 'В Steam Market не хватило подходящих лотов. Для недостающих предметов указаны расчётные float.',
}

type Plan = {
  market_status: MarketStatus
  status: string
  message: string
  target_skin: Skin
  target_adjusted: Float32
  acceptable_output_range: [Float32, Float32]
  contract_size: number
  target_probability: string
  candidate_input_skins: Skin[]
  selected_inputs: PlannedInput[]
  total_price_cents: number
  pricing_available: boolean
  predicted_target_float: Float32
  target_distance: Float32
  target_wear: Wear
  all_outcomes: Outcome[]
  optimizer: string
  warnings: string[]
}

type Simulation = {
  valid: boolean
  contract_size: number
  input_rarity: Rarity
  average_adjusted: Float32
  outcomes: Outcome[]
  warnings: string[]
}

type PartialOutcome = {
  skin_id: string
  skin_name: string
  collection_name: string
  known_inputs_from_collection: number
  probability_min: number
  probability_max: number
  predicted_float_min: Float32
  predicted_float_max: Float32
}

type PartialSimulation = {
  input_rarity: Rarity
  selected_slots: number
  floats_specified: number
  remaining_float_slots: number
  outcomes: PartialOutcome[]
}

type OwnedInput = { skinId: string; floatValue: string }
type Variant = 'normal' | 'stattrak'
type PlanRequestState =
  | { status: 'pending' }
  | { status: 'success'; data: Plan; variant: Variant }
  | { status: 'error'; message: string }

type InventoryResult = {
  inputs: OwnedInput[]
  variant: Variant
  exact?: Simulation
  partial?: PartialSimulation
  error?: string
}

type TargetMode = 'exact' | 'maximum' | 'range'
type AppMode = 'plan' | 'simulate'

type DesktopSettings = {
  marketEnabled: boolean
  liveMarketNoticeAcknowledged: boolean
}

const rarityLabel: Record<Rarity, string> = {
  consumer: 'Consumer',
  industrial: 'Industrial',
  mil_spec: 'Mil-Spec',
  restricted: 'Restricted',
  classified: 'Classified',
  covert: 'Covert',
  extraordinary: 'Extraordinary',
}

const nextRarity: Partial<Record<Rarity, Rarity>> = {
  consumer: 'industrial',
  industrial: 'mil_spec',
  mil_spec: 'restricted',
  restricted: 'classified',
  classified: 'covert',
}

function money(cents: number | null) {
  if (cents === null) return '—'
  return new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' }).format(cents / 100)
}

function hasFiniteFloat(value: string) {
  return value.trim() !== '' && Number.isFinite(Number(value))
}

function percentRange(minimum: number, maximum: number) {
  const min = `${(minimum * 100).toFixed(2)}%`
  const max = `${(maximum * 100).toFixed(2)}%`
  return min === max ? min : `${min} — ${max}`
}

function FloatValue({ value }: { value: Float32 }) {
  return <span className="mono">{value.display}</span>
}

function ExternalLink({ href, children }: { href: string; children: React.ReactNode }) {
  const [openError, setOpenError] = useState(false)
  async function openExternally(event: React.MouseEvent<HTMLAnchorElement>) {
    if (!isTauri) return
    event.preventDefault()
    let protocol = ''
    try { protocol = new URL(href).protocol } catch { return }
    if (protocol !== 'https:' && protocol !== 'http:' && protocol !== 'steam:') return
    setOpenError(false)
    try { await openUrl(href) } catch { setOpenError(true) }
  }

  return <><a href={href} target="_blank" rel="noreferrer" onClick={openExternally}>{children}</a>
    {openError && <span role="alert">{href.startsWith('steam:') ? 'Не удалось открыть осмотр в Steam.' : 'Не удалось открыть страницу.'}</span>}
  </>
}

function OutcomeTable({ outcomes }: { outcomes: Outcome[] }) {
  return <div className="table-wrap">
    <table>
      <thead>
        <tr><th>Исход</th><th>Шанс</th><th>Прогноз float</th><th>Износ</th></tr>
      </thead>
      <tbody>
        {outcomes.map((outcome) => <tr key={outcome.skin_id}>
          <td><strong>{outcome.skin_name}</strong><span className="subtle">{outcome.collection_name}</span></td>
          <td>{outcome.probability_percent}</td>
          <td><FloatValue value={outcome.predicted_float} /></td>
          <td>{outcome.wear.name}
            <span className={outcome.wear.near_boundary ? 'subtle boundary-alert' : 'subtle'}>
              {outcome.wear.near_boundary ? '⚠ ' : ''}<FloatValue value={outcome.wear.distance_to_nearest_boundary} /> до <FloatValue value={outcome.wear.nearest_boundary} />
            </span>
          </td>
        </tr>)}
      </tbody>
    </table>
  </div>
}

function errorMessage(problem: unknown, fallback: string) {
  if (problem instanceof Error && problem.message) return problem.message
  if (typeof problem === 'string') return problem
  if (typeof problem === 'object' && problem && 'message' in problem && typeof problem.message === 'string') return problem.message
  return fallback
}

function blankSimulationInputs(): OwnedInput[] {
  return Array.from({ length: 10 }, () => ({ skinId: '', floatValue: '' }))
}

function tradeUpChoices(skins: Skin[], variant: Variant) {
  const eligible = variant === 'stattrak' ? skins.filter(skin => skin.stattrak_supported) : skins
  const tiers = new Set(eligible.map(skin => `${skin.collection_id}/${skin.rarity}`))
  return {
    targets: eligible.filter(skin => skin.rarity === 'covert' && tiers.has(`${skin.collection_id}/classified`)),
    inputs: eligible.filter(skin => {
      const outputTier = nextRarity[skin.rarity]
      return outputTier && tiers.has(`${skin.collection_id}/${outputTier}`)
    }),
  }
}

function VariantField({ value, stattrakAvailable, onChange }: {
  value: Variant
  stattrakAvailable: boolean
  onChange: (variant: Variant) => void
}) {
  return <label>Тип предметов
    <select value={value} onChange={event => onChange(event.target.value as Variant)}>
      <option value="normal">Обычные</option>
      <option value="stattrak" disabled={!stattrakAvailable}>StatTrak™</option>
    </select>
  </label>
}

export default function App() {
  const [catalog, setCatalog] = useState<Catalog | null>(null)
  const [appMode, setAppMode] = useState<AppMode>('plan')
  const [plannerVariant, setPlannerVariant] = useState<Variant>('normal')
  const [targetSkinIds, setTargetSkinIds] = useState<Partial<Record<Variant, string>>>({})
  const [targetQuery, setTargetQuery] = useState<string | null>(null)
  const [targetMode, setTargetMode] = useState<TargetMode>('exact')
  const [targetValue, setTargetValue] = useState('0.150000')
  const [rangeMin, setRangeMin] = useState('0.149500')
  const [rangeMax, setRangeMax] = useState('0.150500')
  const [delta, setDelta] = useState('0.000100')
  const [priority, setPriority] = useState<'cheapest' | 'closest'>('cheapest')
  const [ownedDrafts, setOwnedDrafts] = useState<Record<Variant, Record<string, OwnedInput[]>>>({ normal: {}, stattrak: {} })
  const [planRequest, setPlanRequest] = useState<PlanRequestState | null>(null)
  const planVersion = useRef(0)
  const marketPanel = useRef<HTMLDetailsElement>(null)
  const [simulationVariant, setSimulationVariant] = useState<Variant>('normal')
  const [simulationDrafts, setSimulationDrafts] = useState<Record<Variant, OwnedInput[]>>(() => ({
    normal: blankSimulationInputs(), stattrak: blankSimulationInputs(),
  }))
  const [inventoryResult, setInventoryResult] = useState<InventoryResult | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [settings, setSettings] = useState<DesktopSettings | null>(null)
  const [updatingMarketSettings, setUpdatingMarketSettings] = useState(false)
  const [marketSettingsError, setMarketSettingsError] = useState<string | null>(null)
  const [availableUpdate, setAvailableUpdate] = useState<AppUpdate | null>(null)
  const [installingUpdate, setInstallingUpdate] = useState(false)

  useEffect(() => {
    backend.catalog<Catalog>()
      .then(setCatalog)
      .catch(problem => setError(`Не удалось загрузить локальное ядро: ${problem.message}`))
      .finally(() => setLoading(false))
  }, [])

  useEffect(() => {
    if (!isTauri) return
    void backend.settings<DesktopSettings>().then(setSettings).catch(() => undefined)
    void checkForUpdate().then(setAvailableUpdate).catch(() => undefined)

    function dismissMarketPanel(event: PointerEvent) {
      const panel = marketPanel.current
      if (panel?.open && event.target instanceof Node && !panel.contains(event.target)) panel.open = false
    }

    window.addEventListener('pointerdown', dismissMarketPanel)
    return () => window.removeEventListener('pointerdown', dismissMarketPanel)
  }, [])

  const choices = useMemo(() => ({
    normal: tradeUpChoices(catalog?.skins ?? [], 'normal'),
    stattrak: tradeUpChoices(catalog?.skins ?? [], 'stattrak'),
  }), [catalog])
  const targetChoices = choices[plannerVariant].targets
  const target = targetChoices.find(skin => skin.id === targetSkinIds[plannerVariant])
    ?? targetChoices.find(skin => skin.id === 'awp-dragon-lore')
    ?? targetChoices[0]
  const unconfirmedTarget = Boolean(targetQuery?.trim())
  const inputChoices = choices[plannerVariant].inputs.filter(skin => skin.collection_id === target?.collection_id && skin.rarity === 'classified')
  const ownedInputs = target ? ownedDrafts[plannerVariant][target.collection_id] ?? [] : []
  const hasOwnedDraft = Object.values(ownedDrafts).some(drafts => Object.values(drafts).some(inputs => inputs.length > 0))
  const planResult = planRequest?.status === 'success' ? planRequest : null
  const plan = planResult?.data
  const planning = planRequest?.status === 'pending'
  const planError = planRequest?.status === 'error' ? planRequest.message : null

  const simulationInputs = simulationDrafts[simulationVariant]
  const otherSimulationVariant = simulationVariant === 'normal' ? 'stattrak' : 'normal'
  const hasOtherSimulationDraft = simulationDrafts[otherSimulationVariant].some(input => input.skinId || input.floatValue)
  const simulationSkinChoices = useMemo(() => [...choices[simulationVariant].inputs]
    .sort((left, right) => `${left.name} ${left.collection_name}`.localeCompare(`${right.name} ${right.collection_name}`)), [choices, simulationVariant])

  const simulationRarity = useMemo(() => {
    const firstSkinId = simulationInputs.find(input => input.skinId)?.skinId
    return simulationSkinChoices.find(skin => skin.id === firstSkinId)?.rarity ?? null
  }, [simulationInputs, simulationSkinChoices])
  const filteredSimulationSkinChoices = useMemo(() => simulationRarity
    ? simulationSkinChoices.filter(skin => skin.rarity === simulationRarity)
    : simulationSkinChoices, [simulationRarity, simulationSkinChoices])
  const filledSlots = simulationInputs.filter(input => input.skinId && hasFiniteFloat(input.floatValue)).length
  const selectedSlots = simulationInputs.filter(input => input.skinId).length
  const simulationReady = filledSlots === 10
  const invalidSlot = simulationInputs.findIndex(input => input.skinId && input.floatValue.trim() && !hasFiniteFloat(input.floatValue))
  const currentInventory = inventoryResult?.inputs === simulationInputs && inventoryResult.variant === simulationVariant ? inventoryResult : null
  const simulation = currentInventory?.exact
  const partialSimulation = currentInventory?.partial
  const simulationError = invalidSlot >= 0 ? `Предмет ${invalidSlot + 1}: введите конечное число в поле float.` : currentInventory?.error

  function invalidatePlan() {
    planVersion.current += 1
    setPlanRequest(null)
  }

  function selectTarget(id: string) {
    if (id === target?.id) return
    invalidatePlan()
    setTargetSkinIds(current => ({ ...current, [plannerVariant]: id }))
  }

  function revealMarketSettings() {
    if (!marketPanel.current) return
    marketPanel.current.open = true
    marketPanel.current.querySelector('summary')?.focus()
  }

  function editOwnedInputs(edit: (inputs: OwnedInput[]) => OwnedInput[]) {
    if (!target) return
    const collectionId = target.collection_id
    setOwnedDrafts(current => ({
      ...current,
      [plannerVariant]: {
        ...current[plannerVariant],
        [collectionId]: edit(current[plannerVariant][collectionId] ?? []),
      },
    }))
  }

  function addOwned() {
    const firstInput = inputChoices[0]
    if (!firstInput) return
    invalidatePlan()
    editOwnedInputs(inputs => [...inputs, { skinId: firstInput.id, floatValue: '0.02142857' }])
  }

  function updateOwned(index: number, patch: Partial<OwnedInput>) {
    editOwnedInputs(inputs => inputs.map((input, position) => position === index ? { ...input, ...patch } : input))
  }

  function removeOwned(index: number) {
    invalidatePlan()
    editOwnedInputs(inputs => inputs.filter((_, position) => position !== index))
  }

  function updateSimulationInput(index: number, patch: Partial<OwnedInput>) {
    setSimulationDrafts(current => ({
      ...current,
      [simulationVariant]: current[simulationVariant].map((input, position) => position === index ? { ...input, ...patch } : input),
    }))
  }

  function resetSimulation() {
    setSimulationDrafts(current => ({ ...current, [simulationVariant]: blankSimulationInputs() }))
  }

  function changeSimulationVariant(variant: Variant) {
    setSimulationVariant(variant)
    setInventoryResult(null)
  }

  function openPlanInSimulator() {
    if (!planResult) return
    const { data, variant } = planResult
    const inputs = data.selected_inputs.map(item => ({ skinId: item.skin_id, floatValue: String(item.float_value.value) }))
    setSimulationDrafts(current => ({ ...current, [variant]: inputs }))
    changeSimulationVariant(variant)
    setAppMode('simulate')
  }

  async function requestPlan(event: FormEvent) {
    event.preventDefault()
    if (!target || unconfirmedTarget || updatingMarketSettings || planning) return
    const version = ++planVersion.current
    const invalidOwned = ownedInputs.findIndex(input => !hasFiniteFloat(input.floatValue))
    if (invalidOwned >= 0) {
      setPlanRequest({ status: 'error', message: `Укажите числовой float для своего предмета в слоте ${invalidOwned + 1}.` })
      return
    }
    const goalValues = targetMode === 'range' ? [rangeMin, rangeMax] : [targetValue]
    if (![...goalValues, delta].every(hasFiniteFloat)) {
      setPlanRequest({ status: 'error', message: 'Укажите числовые значения для цели и допустимого отклонения.' })
      return
    }
    setPlanRequest({ status: 'pending' })
    const targetPayload = targetMode === 'range'
      ? { mode: 'range', min: Number(rangeMin), max: Number(rangeMax) }
      : { mode: targetMode, value: Number(targetValue) }
    const payload = {
      target_skin_id: target.id,
      target: targetPayload,
      stattrak: plannerVariant === 'stattrak',
      delta: Number(delta),
      priority,
      owned_inputs: ownedInputs.map(input => ({ skin_id: input.skinId, float_value: Number(input.floatValue) })),
    }
    try {
      const data = await backend.plan<Plan>(payload)
      if (version === planVersion.current) setPlanRequest({ status: 'success', data, variant: plannerVariant })
    } catch (problem) {
      if (version === planVersion.current) {
        setPlanRequest({ status: 'error', message: errorMessage(problem, 'Не удалось рассчитать план') })
      }
    }
  }

  useEffect(() => {
    if (appMode !== 'simulate' || invalidSlot >= 0 || !simulationRarity) return
    let cancelled = false
    async function calculate() {
      const result: InventoryResult = { inputs: simulationInputs, variant: simulationVariant }
      const stattrak = simulationVariant === 'stattrak'
      try {
        if (simulationReady) {
          const inputs = simulationInputs.map(input => ({ skin_id: input.skinId, float_value: Number(input.floatValue) }))
          result.exact = await backend.analyze<Simulation>({ contract_size: 10, stattrak, inputs })
        } else {
          const inputs = simulationInputs.map(input => input.skinId ? {
            skin_id: input.skinId,
            float_value: input.floatValue.trim() ? Number(input.floatValue) : undefined,
          } : null)
          result.partial = await backend.previewPartial<PartialSimulation>({ stattrak, inputs })
        }
      } catch (problem) {
        result.error = errorMessage(problem, 'Не удалось рассчитать контракт')
      }
      if (!cancelled) setInventoryResult(result)
    }
    const timer = window.setTimeout(() => { void calculate() }, 150)
    return () => { cancelled = true; window.clearTimeout(timer) }
  }, [appMode, simulationInputs, simulationRarity, simulationReady, invalidSlot, simulationVariant])

  async function updateMarketSettings(update: () => Promise<DesktopSettings>) {
    invalidatePlan()
    setUpdatingMarketSettings(true)
    setMarketSettingsError(null)
    try {
      setSettings(await update())
    } catch (problem) {
      setMarketSettingsError(errorMessage(problem, 'Не удалось изменить настройки Market'))
    } finally {
      setUpdatingMarketSettings(false)
    }
  }

  async function installUpdate() {
    if (!availableUpdate) return
    setInstallingUpdate(true)
    try {
      await availableUpdate.install()
    } catch (problem) {
      setInstallingUpdate(false)
      setError(problem instanceof Error ? problem.message : 'Не удалось установить обновление')
    }
  }

  if (loading) return <main className="loading"><div className="orbit" />Загрузка…</main>

  const allOwned = plan?.selected_inputs.length === 10 && plan.selected_inputs.every(input => input.owned)
  const hasMarketPrices = plan?.market_status === 'live' && plan.pricing_available

  return <>
    <header className="app-bar">
      <div className="container app-bar-inner">
        <strong className="wordmark"><span className="brand-mark" aria-hidden="true" />Floatcraft</strong>
        <nav className="mode-switch" aria-label="Режим работы">
          <button type="button" aria-pressed={appMode === 'plan'} onClick={() => setAppMode('plan')}>Подбор</button>
          <button type="button" aria-pressed={appMode === 'simulate'} onClick={() => setAppMode('simulate')}>Симулятор</button>
        </nav>
        {isTauri && settings && <details className="market-menu" ref={marketPanel} onKeyDown={event => {
          if (event.key !== 'Escape' || !event.currentTarget.open) return
          event.preventDefault()
          event.currentTarget.open = false
          event.currentTarget.querySelector('summary')?.focus()
        }}>
          <summary>
            <span className={settings.marketEnabled && settings.liveMarketNoticeAcknowledged ? 'market-dot live' : 'market-dot'} aria-hidden="true" />
            <span>Steam Market</span>
            <small>{settings.marketEnabled
              ? settings.liveMarketNoticeAcknowledged ? 'Включён' : 'Нужно подтверждение'
              : 'Выключен'}</small>
          </summary>
          <div className="market-panel">
            <label className="market-toggle">
              <input type="checkbox" checked={settings.marketEnabled} disabled={updatingMarketSettings} onChange={event => {
                const enabled = event.target.checked
                void updateMarketSettings(() => backend.setMarketEnabled<DesktopSettings>(enabled))
              }} /> Получать live-лоты Steam Market
            </label>
            {settings.marketEnabled && !settings.liveMarketNoticeAcknowledged && <>
              <p>Приложение подбирает предметы по публичным лотам Steam Market. Наличие и цены могут меняться.</p>
              <button className="secondary" type="button" disabled={updatingMarketSettings}
                onClick={() => void updateMarketSettings(backend.acknowledgeLiveMarketNotice<DesktopSettings>)}>Понимаю, включить live Market</button>
            </>}
            {marketSettingsError && <p className="inline-error" role="alert">{marketSettingsError}</p>}
          </div>
        </details>}
      </div>
    </header>

    <main className="container page">
      {isTauri && availableUpdate && <section className="update-banner">
        <div><strong>Доступна Floatcraft {availableUpdate.version}</strong>{availableUpdate.body && <p>{availableUpdate.body}</p>}</div>
        <button className="secondary" type="button" disabled={installingUpdate}
          onClick={() => void installUpdate()}>{installingUpdate ? 'Устанавливаю…' : 'Скачать и перезапустить'}</button>
      </section>}

      {error && <p className="inline-error" role="alert">{error}</p>}

      {appMode === 'plan' && <div className="workspace">
        <form className="panel planner" onSubmit={requestPlan}>
          <h1>Подбор контракта</h1>
          <TargetSearch key={plannerVariant} skins={targetChoices} selected={target} query={targetQuery}
            onQueryChange={setTargetQuery} onSelect={selectTarget} />
          {target && <div className="target-details">
            <div className="target-collection">
              <span>{target.collection_name}</span>
              <span><span className="rarity-dot covert" aria-hidden="true" />{rarityLabel[target.rarity]}</span>
            </div>
            <div className="cap-row"><span>Float скина</span><span className="mono">{target.min_float.toFixed(9)} – {target.max_float.toFixed(9)}</span></div>
            <div className="float-track" aria-hidden="true">
              <span style={{ left: `${target.min_float * 100}%`, width: `${(target.max_float - target.min_float) * 100}%` }} />
            </div>
          </div>}

          <div className="planner-fields" onChange={invalidatePlan}>
            <div className="form-grid two">
              <VariantField value={plannerVariant} stattrakAvailable={choices.stattrak.targets.length > 0} onChange={variant => {
                setPlannerVariant(variant)
                setTargetQuery(null)
              }} />
              <label>Тип цели
                <select value={targetMode} onChange={event => setTargetMode(event.target.value as TargetMode)}>
                  <option value="exact">Точно</option>
                  <option value="maximum">Не выше</option>
                  <option value="range">Диапазон</option>
                </select>
              </label>
            </div>
            {targetMode === 'range' ? <div className="form-grid two">
              <label>Float от<input inputMode="decimal" value={rangeMin} onChange={event => setRangeMin(event.target.value)} /></label>
              <label>Float до<input inputMode="decimal" value={rangeMax} onChange={event => setRangeMax(event.target.value)} /></label>
            </div> : <label>Целевой float<input inputMode="decimal" value={targetValue} onChange={event => setTargetValue(event.target.value)} /></label>}
            <details className="advanced">
              <summary>Допуск и приоритет</summary>
              <div className="form-grid two">
                <label>Допуск float<input inputMode="decimal" value={delta} onChange={event => setDelta(event.target.value)} /></label>
                <label>Приоритет
                  <select value={priority} onChange={event => setPriority(event.target.value as 'cheapest' | 'closest')}>
                    <option value="cheapest">Низкая цена</option>
                    <option value="closest">Ближе к float</option>
                  </select>
                </label>
              </div>
            </details>
          </div>

          <section className="planner-owned" aria-label="Мои предметы">
            <div className="section-heading">
              <h2>Мои предметы <span className="slot-count">{ownedInputs.length}/10</span></h2>
              <button type="button" className="text-button" onClick={addOwned} disabled={!inputChoices.length || ownedInputs.length >= 10}>+ Добавить предмет</button>
            </div>
            {ownedInputs.length === 0 && hasOwnedDraft && <p className="subtle">Предметы из других коллекций или другого типа сохранены.</p>}
            {ownedInputs.length > 0 && <div className="owned-list" onChange={invalidatePlan}>
              {ownedInputs.map((input, index) => <div className="owned-row" key={index}>
                <span className="slot">{index + 1}</span>
                <select aria-label={`Уже есть предмет ${index + 1}`} value={input.skinId}
                  onChange={event => updateOwned(index, { skinId: event.target.value })}>
                  {inputChoices.map(skin => <option value={skin.id} key={skin.id}>{skin.name}</option>)}
                </select>
                <input aria-label={`Float своего предмета ${index + 1}`} inputMode="decimal" value={input.floatValue}
                  onChange={event => updateOwned(index, { floatValue: event.target.value })} />
                <button type="button" className="icon-button" onClick={() => removeOwned(index)} aria-label="Удалить предмет">×</button>
              </div>)}
            </div>}
          </section>

          {unconfirmedTarget && <p className="target-confirm" role="status">Выберите скин из списка или отмените поиск клавишей Esc.</p>}
          <button className="primary" type="submit" disabled={planning || updatingMarketSettings || !target || unconfirmedTarget}>
            {planning ? 'Подбираю комбинацию…' : 'Подобрать предметы'}
          </button>
        </form>

        <section className="panel result-panel" aria-labelledby="plan-results">
          <div className="section-heading">
            <h2 id="plan-results">Результат подбора</h2>
            {plan && <span className={`result-status ${plan.status}`}>{plan.status === 'closest' ? 'Ближайший вариант' : 'Подходит'}</span>}
          </div>
          {planning && <div className="empty-state" role="status"><span className="orbit" aria-hidden="true" />Проверяем варианты контракта…</div>}
          {planError && <p className="inline-error" role="alert">{planError}</p>}
          {!planRequest && <div className="empty-state"><p>Задайте float и нажмите «Подобрать предметы».</p></div>}
          {plan && <>
            <div className="result-intro">
              <h3>{plan.target_skin?.name ?? target?.name}</h3>
              <p role="status">
                {allOwned ? 'Все десять предметов уже у вас.' : marketExplanation[plan.market_status]}
              </p>
              {!allOwned && plan.market_status === 'consent_required' && isTauri && settings &&
                <button type="button" className="text-button" onClick={revealMarketSettings}>Настройки Steam Market</button>}
            </div>
            <div className="metric-grid">
              <div className="metric"><span>Прогноз float</span><strong><FloatValue value={plan.predicted_target_float} /></strong><small>{plan.target_wear.name}</small></div>
              <div className="metric"><span>Шанс получить скин</span><strong>{plan.target_probability}</strong></div>
              <div className="metric"><span>Цена недостающих</span><strong>{allOwned ? money(0) : hasMarketPrices ? money(plan.total_price_cents) : '—'}</strong></div>
            </div>

            <div className="section-heading result-items-heading">
              <div>
                <h3>Состав контракта</h3>
                <span className="subtle">Допустимый float <FloatValue value={plan.acceptable_output_range[0]} /> – <FloatValue value={plan.acceptable_output_range[1]} /></span>
              </div>
              <button type="button" className="secondary" onClick={openPlanInSimulator}>Открыть в симуляторе</button>
            </div>
            <div className="table-wrap"><table>
              <thead><tr><th>№</th><th>Предмет</th><th>Float</th><th>Цена</th><th>Лот</th></tr></thead>
              <tbody>{plan.selected_inputs.map(input => <tr key={`${input.slot}-${input.listing_id ?? 'owned'}`}>
                <td className="slot-number">{input.slot}</td>
                <td><strong>{input.skin_name}</strong>
                  <span className="subtle">{input.owned ? 'Уже есть' : hasMarketPrices && input.market_url ? 'Steam Market' : 'Расчётный float'}</span>
                </td>
                <td><FloatValue value={input.float_value} /></td>
                <td className="nowrap">{!input.owned && hasMarketPrices ? money(input.price_cents) : '—'}</td>
                <td>{hasMarketPrices && input.market_url ? <div className="listing-links">
                  <ExternalLink href={input.market_url}>Открыть</ExternalLink>
                  {input.inspect_link && <ExternalLink href={input.inspect_link}>Проверить</ExternalLink>}
                </div> : '—'}</td>
              </tr>)}</tbody>
            </table></div>

            <details className="outcomes-disclosure">
              <summary>Все исходы <span className="slot-count">{plan.all_outcomes.length}</span></summary>
              <OutcomeTable outcomes={plan.all_outcomes} />
            </details>
          </>}
        </section>
      </div>}

      {appMode === 'simulate' && <div className="workspace simulator">
        <section className="panel simulator-inputs" aria-labelledby="simulator-heading">
          <div className="section-heading">
            <h1 id="simulator-heading">Симулятор</h1>
            <VariantField value={simulationVariant} stattrakAvailable={choices.stattrak.inputs.length > 0} onChange={changeSimulationVariant} />
          </div>
          <div className="simulation-progress">
            <div className="progress-label">
              <span>Выбрано <strong>{selectedSlots}/10</strong></span>
              <span>С float <strong>{filledSlots}/10</strong></span>
            </div>
            <progress value={filledSlots} max={10} aria-label="Слоты с указанным float" />
          </div>
          <p className="simulation-rarity-note">
            {simulationRarity ? <>Редкость предметов <strong>{rarityLabel[simulationRarity]}</strong></> : 'Первый предмет задаёт редкость контракта.'}
            {!simulationRarity && hasOtherSimulationDraft && ' Предметы другого типа сохранены.'}
          </p>

          <div className="owned-list">
            {simulationInputs.map((input, index) => <div className="simulation-row" key={index}>
              <span className={input.skinId && hasFiniteFloat(input.floatValue) ? 'slot filled' : 'slot'}>{index + 1}</span>
              <select aria-label={`Предмет ${index + 1}`} value={input.skinId}
                onChange={event => updateSimulationInput(index, { skinId: event.target.value })}>
                <option value="">Выберите предмет</option>
                {filteredSimulationSkinChoices.map(skin => <option value={skin.id} key={skin.id}>{skin.name} · {skin.collection_name}</option>)}
              </select>
              <input aria-label={`Float предмета ${index + 1}`} aria-invalid={invalidSlot === index}
                aria-describedby={invalidSlot === index ? 'simulation-error' : undefined} inputMode="decimal"
                placeholder="Float" value={input.floatValue} onChange={event => updateSimulationInput(index, { floatValue: event.target.value })} />
            </div>)}
          </div>
          {simulationInputs.some(input => input.skinId || input.floatValue) &&
            <button type="button" className="text-button reset" onClick={resetSimulation}>Начать другой контракт</button>}
        </section>

        <section className="panel result-panel simulation-results" aria-labelledby="simulation-results">
          <div className="section-heading">
            <h2 id="simulation-results">Прогноз контракта</h2>
            {simulation && <span className="result-status exact">Точный расчёт</span>}
            {partialSimulation && <span className="result-status preview">Предварительно</span>}
          </div>
          {simulationError && <p id="simulation-error" className="inline-error" role="alert">{simulationError}</p>}
          {!simulationRarity && <div className="empty-state"><p>Выберите хотя бы один предмет, чтобы увидеть возможные исходы.</p></div>}
          {simulationRarity && !currentInventory && !simulationError &&
            <div className="empty-state" role="status"><span className="orbit" aria-hidden="true" />Пересчитываем прогноз…</div>}
          {!simulationReady && partialSimulation && <>
            <h3>Что уже может выпасть</h3>
            <p className="subtle preview-note">Диапазоны учитывают выбранные коллекции и введённые float. Новые коллекции могут добавить исходы.</p>
            <div className="table-wrap"><table>
              <thead><tr><th>Исход</th><th>Шанс</th><th>Возможный float</th></tr></thead>
              <tbody>{partialSimulation.outcomes.map(outcome => <tr key={outcome.skin_id}>
                <td><strong>{outcome.skin_name}</strong><span className="subtle">{outcome.collection_name} · {outcome.known_inputs_from_collection}/10</span></td>
                <td>{percentRange(outcome.probability_min, outcome.probability_max)}</td>
                <td><FloatValue value={outcome.predicted_float_min} /> – <FloatValue value={outcome.predicted_float_max} /></td>
              </tr>)}</tbody>
            </table></div>
          </>}
          {simulation && <>
            <p className="average">Средний нормализованный float: <FloatValue value={simulation.average_adjusted} /></p>
            <OutcomeTable outcomes={simulation.outcomes} />
          </>}
        </section>
      </div>}
    </main>
  </>
}
