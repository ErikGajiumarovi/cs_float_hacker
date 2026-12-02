import { FormEvent, useEffect, useMemo, useRef, useState } from 'react'
import { openUrl } from '@tauri-apps/plugin-opener'
import { backend, isTauri } from './backend'
import { AppUpdate, checkForUpdate } from './updates'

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
        <tr><th>Исход</th><th>Шанс</th><th>Прогноз float</th><th>Состояние</th><th>Ближайшая граница</th></tr>
      </thead>
      <tbody>
        {outcomes.map((outcome) => <tr key={outcome.skin_id}>
          <td><strong>{outcome.skin_name}</strong><span className="subtle">{outcome.collection_name}</span></td>
          <td>{outcome.probability_percent}</td>
          <td><FloatValue value={outcome.predicted_float} /></td>
          <td>{outcome.wear.name}</td>
          <td className={outcome.wear.near_boundary ? 'boundary-alert' : ''}>
            {outcome.wear.near_boundary ? '⚠ ' : ''}<FloatValue value={outcome.wear.distance_to_nearest_boundary} /> до <FloatValue value={outcome.wear.nearest_boundary} />
          </td>
        </tr>)}
      </tbody>
    </table>
  </div>
}

function planSummary(status: string, hasMarketPrices: boolean) {
  if (status === 'closest') return 'Показан ближайший вариант к заданному float.'
  return hasMarketPrices ? 'Найден набор лотов под вашу цель.' : 'Расчётный контракт попадает в заданный диапазон.'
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
  const [targetMode, setTargetMode] = useState<TargetMode>('exact')
  const [targetValue, setTargetValue] = useState('0.150000')
  const [rangeMin, setRangeMin] = useState('0.149500')
  const [rangeMax, setRangeMax] = useState('0.150500')
  const [delta, setDelta] = useState('0.000100')
  const [priority, setPriority] = useState<'cheapest' | 'closest'>('cheapest')
  const [ownedDrafts, setOwnedDrafts] = useState<Record<Variant, Record<string, OwnedInput[]>>>({ normal: {}, stattrak: {} })
  const [planRequest, setPlanRequest] = useState<PlanRequestState | null>(null)
  const planVersion = useRef(0)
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
  }, [])

  const choices = useMemo(() => ({
    normal: tradeUpChoices(catalog?.skins ?? [], 'normal'),
    stattrak: tradeUpChoices(catalog?.skins ?? [], 'stattrak'),
  }), [catalog])
  const targetChoices = choices[plannerVariant].targets
  const target = targetChoices.find(skin => skin.id === targetSkinIds[plannerVariant])
    ?? targetChoices.find(skin => skin.id === 'awp-dragon-lore')
    ?? targetChoices[0]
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
    if (!target || updatingMarketSettings || planning) return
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

  return <main>
    {isTauri && settings && <section className="container desktop-banner">
      <label className="market-toggle"><input type="checkbox" checked={settings.marketEnabled} disabled={updatingMarketSettings} onChange={event => {
        const enabled = event.target.checked
        void updateMarketSettings(() => backend.setMarketEnabled<DesktopSettings>(enabled))
      }} /> Получать live-лоты Steam Market</label>
      {settings.marketEnabled && !settings.liveMarketNoticeAcknowledged && <div className="market-disclosure">
        <p><strong>Перед первым запросом:</strong> приложение использует публичные предложения Steam Market для подбора предметов. Доступность и цены могут меняться.</p>
        <button className="secondary" type="button" disabled={updatingMarketSettings} onClick={() => void updateMarketSettings(backend.acknowledgeLiveMarketNotice<DesktopSettings>)}>Понимаю, включить live Market</button>
      </div>}
      {marketSettingsError && <p role="alert">{marketSettingsError}</p>}
    </section>}

    {isTauri && availableUpdate && <section className="container desktop-banner update-banner">
      <div><strong>Доступна Floatcraft {availableUpdate.version}</strong>{availableUpdate.body && <p>{availableUpdate.body}</p>}</div>
      <button className="primary" type="button" disabled={installingUpdate} onClick={() => void installUpdate()}>{installingUpdate ? 'Устанавливаю…' : 'Скачать и перезапустить'}</button>
    </section>}

    {error && <section className="container error"><strong>Расчёт остановлен:</strong> {error}</section>}

    <section className="container mode-switch" aria-label="Режим работы">
      <button className={appMode === 'plan' ? 'mode-button active' : 'mode-button'} type="button" onClick={() => setAppMode('plan')}>
        <strong>Хочу получить</strong><span>Подобрать предметы для покупки</span>
      </button>
      <button className={appMode === 'simulate' ? 'mode-button active' : 'mode-button'} type="button" onClick={() => setAppMode('simulate')}>
        <strong>У меня есть предметы</strong><span>Симулировать контракт</span>
      </button>
    </section>

    {appMode === 'plan' && <>
    {planError && <section className="container error" role="alert">{planError}</section>}
    <section className="container workspace">
      <form className="planner card" onChange={invalidatePlan} onSubmit={requestPlan}>
        <div className="section-heading"><div><h2>Что хотите получить?</h2></div><span className="tag">Контракт из 10 предметов</span></div>
        <div className="planner-layout">
          <div className="planner-target">
            <label>Целевой skin
              <select value={target?.id ?? ''} disabled={!target} onChange={event => {
                const id = event.target.value
                setTargetSkinIds(current => ({ ...current, [plannerVariant]: id }))
              }}>
                {!target && <option value="">Нет доступных целей</option>}
                {targetChoices.map(skin => <option key={skin.id} value={skin.id}>{skin.name} · {skin.collection_name}</option>)}
              </select>
            </label>
            {target && <div className="cap-row"><span>Cap</span><span className="mono">{target.min_float.toFixed(9)}</span> — <span className="mono">{target.max_float.toFixed(9)}</span><span>· {rarityLabel[target.rarity]}</span></div>}

            <div className="form-grid three">
              <label>Тип цели
                <select value={targetMode} onChange={event => setTargetMode(event.target.value as TargetMode)}>
                  <option value="exact">Точное значение</option>
                  <option value="maximum">Не выше</option>
                  <option value="range">Диапазон</option>
                </select>
              </label>
              {targetMode === 'range' ? <>
                <label>Min float<input inputMode="decimal" value={rangeMin} onChange={event => setRangeMin(event.target.value)} /></label>
                <label>Max float<input inputMode="decimal" value={rangeMax} onChange={event => setRangeMax(event.target.value)} /></label>
              </> : <label>Target float<input inputMode="decimal" value={targetValue} onChange={event => setTargetValue(event.target.value)} /></label>}
              <label>δ результата<input inputMode="decimal" value={delta} onChange={event => setDelta(event.target.value)} /></label>
            </div>

            <div className="form-grid two lower-fields">
              <VariantField value={plannerVariant} stattrakAvailable={choices.stattrak.targets.length > 0} onChange={setPlannerVariant} />
              <label>Приоритет
                <select value={priority} onChange={event => setPriority(event.target.value as 'cheapest' | 'closest')}>
                  <option value="cheapest">Самый дешёвый в цели</option>
                  <option value="closest">Самый близкий float</option>
                </select>
              </label>
            </div>
          </div>
          <div className="planner-owned">
            <div className="section-heading compact"><div><h3>Уже есть {ownedInputs.length} / 10</h3></div><button type="button" className="text-button" onClick={addOwned} disabled={!inputChoices.length || ownedInputs.length >= 10}>+ Добавить предмет</button></div>
            {ownedInputs.length === 0 ? <p className="empty">{hasOwnedDraft ? 'Предметы из других коллекций или другого типа сохранены.' : 'Можно оставить пустым или добавить свои предметы.'}</p> : <div className="owned-list">
              {ownedInputs.map((input, index) => <div className="owned-row" key={index}>
                <span className="slot">{index + 1}</span>
                <select aria-label={`Уже есть предмет ${index + 1}`} value={input.skinId} onChange={event => updateOwned(index, { skinId: event.target.value })}>
                  {inputChoices.map(skin => <option value={skin.id} key={skin.id}>{skin.name}</option>)}
                </select>
                <input aria-label={`Float owned item ${index + 1}`} inputMode="decimal" value={input.floatValue} onChange={event => updateOwned(index, { floatValue: event.target.value })} />
                <button type="button" className="icon-button" onClick={() => removeOwned(index)} aria-label="Удалить предмет">×</button>
              </div>)}
            </div>}
          </div>
        </div>
        <button className="primary" disabled={planning || updatingMarketSettings || !target}>{planning ? 'Подбираю комбинацию…' : 'Подобрать предметы →'}</button>
      </form>

    </section>

    {plan && <section className="container results">
      <div className="result-banner">
        <span className={`status ${plan.status}`}>{plan.status === 'closest' ? 'ближайший вариант' : 'подходит'}</span>
        <div><strong>{planSummary(plan.status, hasMarketPrices)}</strong>
          <p>{allOwned ? 'Все десять предметов уже у вас.' : marketExplanation[plan.market_status]}</p>
        </div>
        <button className="secondary" onClick={openPlanInSimulator}>Открыть в симуляторе</button>
      </div>
      <div className="metric-grid">
        <div className="metric"><span>Прогноз target float</span><strong><FloatValue value={plan.predicted_target_float} /></strong><small>{plan.target_wear.name}</small></div>
        <div className="metric"><span>Шанс названия</span><strong>{plan.target_probability}</strong><small>не зависит от float</small></div>
        <div className="metric"><span>Цена недостающих</span><strong>{allOwned ? money(0) : hasMarketPrices ? money(plan.total_price_cents) : '—'}</strong></div>
      </div>

      <div className="result-columns">
      <div className="card result-card">
        <div className="section-heading"><div><h2>Предметы для контракта</h2></div><span className="subtle">Допустимый результат: <FloatValue value={plan.acceptable_output_range[0]} /> — <FloatValue value={plan.acceptable_output_range[1]} /></span></div>
        <div className="table-wrap"><table>
          <thead><tr><th>№</th><th>Предмет</th><th>Float</th><th>Цена</th><th>Ссылка</th></tr></thead>
          <tbody>{plan.selected_inputs.map(input => <tr key={`${input.slot}-${input.listing_id ?? 'owned'}`}>
            <td><span className="slot">{input.slot}</span></td>
            <td><strong>{input.skin_name}</strong></td>
            <td><FloatValue value={input.float_value} /></td>
            <td>{input.owned ? 'ваш предмет' : hasMarketPrices ? money(input.price_cents) : '—'}</td>
            <td>{hasMarketPrices && input.market_url ? <><ExternalLink href={input.market_url}>Открыть ↗</ExternalLink>{input.inspect_link && <> · <ExternalLink href={input.inspect_link}>Проверить ↗</ExternalLink></>}</> : '—'}</td>
          </tr>)}</tbody>
        </table></div>
      </div>
      <div className="card result-card"><div className="section-heading"><div><h2>Возможные результаты</h2></div></div><OutcomeTable outcomes={plan.all_outcomes} /></div>
      </div>
    </section>}
    </>}

    {appMode === 'simulate' && <section className="container simulator card">
      <div className="section-heading"><div><h2>Что у вас уже есть?</h2><p>Выберите 10 предметов и укажите их exact float. После заполнения последнего слота результаты появятся автоматически.</p></div>
        <VariantField value={simulationVariant} stattrakAvailable={choices.stattrak.inputs.length > 0} onChange={changeSimulationVariant} />
      </div>
      <div className="simulation-rarity-note">
        {simulationRarity ? <>Выбрана rarity: <strong>{rarityLabel[simulationRarity]}</strong>. Для остальных слотов доступны только предметы той же rarity — как в CS2.</> : 'Выберите первый предмет — он задаст rarity для всего контракта.'}
        {!simulationRarity && hasOtherSimulationDraft && ' Предметы другого типа сохранены.'}
      </div>
      <div>
        <div className="owned-list simulation-inputs">
          {simulationInputs.map((input, index) => <div className="owned-row" key={index}>
            <span className="slot">{index + 1}</span>
            <select aria-label={`Предмет ${index + 1}`} value={input.skinId} onChange={event => updateSimulationInput(index, { skinId: event.target.value })}>
              <option value="">Выберите предмет</option>
              {filteredSimulationSkinChoices.map(skin => <option value={skin.id} key={skin.id}>{skin.name} · {skin.collection_name}</option>)}
            </select>
            <input aria-label={`Float предмета ${index + 1}`} inputMode="decimal" placeholder="Exact float" value={input.floatValue} onChange={event => updateSimulationInput(index, { floatValue: event.target.value })} />
          </div>)}
        </div>
        <div className="simulation-status"><span>{simulationReady && !currentInventory ? 'Пересчитываю…' : `Заполнено: ${filledSlots} / 10`}</span>{simulationRarity && <button type="button" className="text-button" onClick={resetSimulation}>Начать другой контракт</button>}</div>
      </div>
      {!simulationReady && partialSimulation && <div className="simulation-output partial-output">
        <div className="section-heading compact"><div><h3>Что уже может выпасть</h3><p>Показаны исходы из выбранных коллекций. Предмет из другой коллекции может добавить исходы. Указанные float уточняют диапазон.</p></div></div>
        <div className="table-wrap"><table><thead><tr><th>Возможный результат</th><th>Шанс с текущими данными</th><th>Выбрано из коллекции</th><th>Возможный float</th></tr></thead><tbody>{partialSimulation.outcomes.map(outcome => <tr key={outcome.skin_id}><td><strong>{outcome.skin_name}</strong><span className="subtle">{outcome.collection_name}</span></td><td>{percentRange(outcome.probability_min, outcome.probability_max)}</td><td>{outcome.known_inputs_from_collection} / 10</td><td><FloatValue value={outcome.predicted_float_min} /> — <FloatValue value={outcome.predicted_float_max} /></td></tr>)}</tbody></table></div>
      </div>}
      {simulationError && <p className="simulation-error" role="alert">{simulationError}</p>}
      {simulation && <div className="simulation-output"><div className="average">Средний adjusted float: <FloatValue value={simulation.average_adjusted} /></div><OutcomeTable outcomes={simulation.outcomes} /></div>}
    </section>}

    <footer className="container footer">Floatcraft</footer>
  </main>
}
