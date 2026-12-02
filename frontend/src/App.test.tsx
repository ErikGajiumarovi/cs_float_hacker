import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import App from './App'

const { invokeMock, desktop } = vi.hoisted(() => ({ invokeMock: vi.fn(), desktop: { enabled: false } }))

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }))
vi.mock('./backend', async importOriginal => {
  const { backend } = await importOriginal<typeof import('./backend')>()
  return { backend, get isTauri() { return desktop.enabled } }
})
vi.mock('./updates', () => ({ checkForUpdate: async () => null }))

const skinDefaults = { collection_id: 'test', collection_name: 'Test', min_float: 0, max_float: 1, stattrak_supported: false }
const inputSkin = { ...skinDefaults, id: 'input', name: 'Input', rarity: 'classified' }
const alternateSkin = { ...inputSkin, id: 'alternate', name: 'Alternate input', min_float: 0.06, max_float: 0.8 }
const outputSkin = { ...skinDefaults, id: 'awp-dragon-lore', name: 'Output', rarity: 'covert' }
const catalog = {
  schema_version: 'fixture-catalog',
  source: { name: 'Fixture', url: 'https://example.test/catalog', license: 'MIT', retrieved_at: 'fixed', note: 'fixture' },
  skins: [
    inputSkin,
    alternateSkin,
    { ...skinDefaults, id: 'other-rarity', name: 'Other rarity', rarity: 'restricted' },
    outputSkin,
    { ...inputSkin, id: 'dead-end', name: 'Dead end', collection_id: 'closed', collection_name: 'Closed' },
    { ...skinDefaults, id: 'wrong-output', name: 'Wrong output tier', collection_id: 'closed', collection_name: 'Closed', rarity: 'extraordinary' },
  ],
  listing_count: 0,
  limitations: [],
}

const stattrakInput = {
  ...inputSkin, id: 'stattrak-input', name: 'Supported input',
  collection_id: 'mixed', collection_name: 'Mixed', stattrak_supported: true,
}
const stattrakTarget = { ...stattrakInput, id: 'stattrak-target', name: 'Supported target', rarity: 'covert' }
const unsupportedInput = { ...stattrakInput, id: 'normal-input', name: 'Normal-only input', stattrak_supported: false }
const inputWithoutStattrakOutput = { ...inputSkin, id: 'unpaired-input', name: 'No StatTrak outcome', stattrak_supported: true }
const targetWithoutStattrakInput = { ...stattrakTarget, id: 'unpaired-target', name: 'No StatTrak input', collection_id: 'closed' }
const variantCatalog = {
  ...catalog,
  skins: [...catalog.skins, stattrakInput, stattrakTarget, unsupportedInput, inputWithoutStattrakOutput, targetWithoutStattrakInput],
}

function float32Value(value: number) {
  const stored = Float32Array.of(value)
  return { value: stored[0], bits: new Uint32Array(stored.buffer)[0], display: stored[0].toFixed(9) }
}

const float32 = float32Value(0.1)
const simulation = {
  valid: true,
  contract_size: 10,
  input_rarity: 'classified',
  average_adjusted: float32,
  outcomes: [{
    skin_id: outputSkin.id,
    skin_name: 'Output',
    collection_name: 'Test',
    probability: 1,
    probability_percent: '100.00%',
    predicted_float: float32,
    wear: { name: 'Minimal Wear', distance_to_nearest_boundary: float32, nearest_boundary: float32, near_boundary: false },
  }],
  warnings: [],
}

const partialSimulation = {
  input_rarity: 'classified',
  selected_slots: 1,
  floats_specified: 0,
  remaining_float_slots: 10,
  outcomes: [{
    skin_id: outputSkin.id,
    skin_name: 'Output',
    collection_name: 'Test',
    known_inputs_from_collection: 1,
    probability_min: 0.1,
    probability_max: 1,
    predicted_float_min: float32,
    predicted_float_max: float32,
  }],
}

const plan = {
  status: 'within_tolerance',
  market_status: 'disabled',
  acceptable_output_range: [float32Value(0), float32Value(0.2)],
  selected_inputs: [9, 1, 6, 4, 8, 2, 5, 0, 7, 3].map((value, index) => {
    const skin = value % 2 === 0 ? inputSkin : alternateSkin
    const rawFloat = 0.1 + value / 100
    return {
      slot: index + 1,
      listing_id: null,
      skin_id: skin.id,
      skin_name: skin.name,
      float_value: float32Value(rawFloat),
      adjusted_float: float32Value((rawFloat - skin.min_float) / (skin.max_float - skin.min_float)),
      price_cents: null,
      market_url: null,
      inspect_link: null,
      owned: true,
    }
  }),
  target_probability: '100.00%',
  pricing_available: false,
  total_price_cents: 0,
  predicted_target_float: float32,
  target_wear: simulation.outcomes[0].wear,
  all_outcomes: simulation.outcomes,
}

const stattrakPlan = {
  ...plan,
  all_outcomes: simulation.outcomes.map(outcome => ({
    ...outcome, skin_id: stattrakTarget.id, skin_name: stattrakTarget.name, collection_name: stattrakTarget.collection_name,
  })),
  selected_inputs: plan.selected_inputs.map(input => ({
    ...input, skin_id: stattrakInput.id, skin_name: stattrakInput.name,
  })),
}

const livePlan = {
  ...plan,
  market_status: 'live',
  pricing_available: true,
  total_price_cents: 9990,
  selected_inputs: plan.selected_inputs.map(input => ({
    ...input, owned: false, price_cents: 999,
    market_url: `https://steamcommunity.com/market/listings/730/item?listing=${input.slot}`,
  })),
}
const unconfirmedPlan = {
  ...plan,
  market_status: 'consent_required',
  selected_inputs: plan.selected_inputs.map(input => ({ ...input, owned: false })),
}

const openSimulatorName = 'Симулятор'
const partialHeading = 'Что уже может выпасть'
const fullResult = 'Средний нормализованный float:'
const submitPlanName = 'Подобрать предметы'
const openPlanName = 'Открыть в симуляторе'

function mockBackend(analyze = async () => simulation, activeCatalog = catalog, planResponse = plan) {
  invokeMock.mockImplementation(async (command: string) => {
    if (command === 'get_catalog') return activeCatalog
    if (command === 'preview_partial_contract') return partialSimulation
    if (command === 'analyze_contract') return analyze()
    if (command === 'plan_contract') return planResponse
    throw new Error(`Unexpected command: ${command}`)
  })
}

async function openSimulator() {
  render(<App />)
  const button = await screen.findByRole('button', { name: openSimulatorName })
  vi.useFakeTimers()
  fireEvent.click(button)
}

function selectItem(slot: number, skinId = 'input') {
  fireEvent.change(screen.getByLabelText(`Предмет ${slot}`), { target: { value: skinId } })
}

function enterFloat(slot: number, value: string) {
  fireEvent.change(screen.getByLabelText(`Float предмета ${slot}`), { target: { value } })
}

function fillContract(filledFloats = 10) {
  for (let slot = 1; slot <= 10; slot += 1) {
    selectItem(slot)
    if (slot <= filledFloats) enterFloat(slot, '0.02142857')
  }
}

function selectVariant(value: 'normal' | 'stattrak') {
  fireEvent.change(screen.getByRole('combobox', { name: 'Тип предметов' }), { target: { value } })
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (error: Error) => void
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise
    reject = rejectPromise
  })
  return { promise, resolve, reject }
}

async function runDebouncedRequests() {
  await act(async () => { await vi.advanceTimersByTimeAsync(1000) })
}

beforeEach(() => mockBackend())

afterEach(() => {
  cleanup()
  desktop.enabled = false
  vi.unstubAllGlobals()
  vi.useRealTimers()
  invokeMock.mockReset()
})

describe('customer interface', () => {
  it('requires an explicit owned float and accepts an explicit zero', async () => {
    mockBackend()
    render(<App />)
    fireEvent.click(await screen.findByRole('button', { name: /Добавить предмет/ }))
    const field = screen.getByLabelText('Float своего предмета 1')
    fireEvent.change(field, { target: { value: '  ' } })
    fireEvent.click(screen.getByRole('button', { name: submitPlanName }))
    expect(screen.getByRole('alert')).toHaveTextContent('слоте 1')
    expect(invokeMock).not.toHaveBeenCalledWith('plan_contract', expect.anything())
    fireEvent.change(field, { target: { value: '0' } })
    fireEvent.click(screen.getByRole('button', { name: submitPlanName }))
    await screen.findByRole('button', { name: openPlanName })
    expect(invokeMock).toHaveBeenCalledWith('plan_contract', expect.objectContaining({
      request: expect.objectContaining({ owned_inputs: [{ skin_id: inputSkin.id, float_value: 0 }] }),
    }))
  })

  it('passes a desktop inspect click to the native opener', async () => {
    desktop.enabled = true
    const nativeInvoke = vi.fn().mockResolvedValue(undefined)
    vi.stubGlobal('__TAURI_INTERNALS__', { invoke: nativeInvoke })
    const href = 'steam://run/730//+csgo_econ_action_preview%20AB10'
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_catalog') return catalog
      if (cmd === 'get_settings') return { marketEnabled: true, liveMarketNoticeAcknowledged: true }
      if (cmd === 'plan_contract') return { ...livePlan, selected_inputs: livePlan.selected_inputs.map(item => ({ ...item, inspect_link: href })) }
      throw new Error(cmd)
    })
    render(<App />)
    fireEvent.click(await screen.findByRole('button', { name: submitPlanName }))
    fireEvent.click((await screen.findAllByRole('link', { name: /Проверить/ }))[0])
    expect(nativeInvoke).toHaveBeenCalledWith('plugin:opener|open_url', { url: href, with: undefined }, undefined)
  })

  it.each([
    ['disabled', /Steam Market выключен/],
    ['consent_required', /подтвердите доступ к Steam Market/],
    ['unavailable', /Не удалось получить лоты/],
    ['insufficient', /не хватило подходящих лотов/],
    ['live', /Цены выбранных лотов/],
  ] as const)('shows the source of the plan and its prices for %s', async (marketStatus, explanation) => {
    const priced = marketStatus === 'live'
    const selected = plan.selected_inputs.map(input => ({
      ...input, owned: false,
      price_cents: priced ? 1405 : null,
      market_url: priced ? `https://steamcommunity.com/market/listings/730/item?listing=${input.slot}` : null,
    }))
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'get_catalog') return catalog
      if (command === 'plan_contract') return {
        ...plan, selected_inputs: selected, market_status: marketStatus,
        pricing_available: priced, total_price_cents: priced ? 14050 : 0,
      }
      throw new Error(command)
    })
    render(<App />)
    fireEvent.click(await screen.findByRole('button', { name: 'Подобрать предметы' }))
    expect(await screen.findByText(explanation)).toBeInTheDocument()
    expect(screen.queryAllByRole('link', { name: /Открыть/ })).toHaveLength(priced ? 10 : 0)
    const cost = screen.getByText('Цена недостающих').parentElement
    expect(cost).toHaveTextContent(priced ? '$140.50' : '—')
  })

  it('keeps developer implementation details out of the planner', async () => {
    render(<App />)

    expect(await screen.findByRole('heading', { name: 'Подбор контракта' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Подобрать предметы' })).toBeInTheDocument()
    expect(screen.queryByText(/Native Rust/i)).not.toBeInTheDocument()
    expect(screen.queryByText(/IEEE-754/i)).not.toBeInTheDocument()
    expect(screen.queryByText(/reverse trade-up planner/i)).not.toBeInTheDocument()
    expect(screen.queryByText(/catalog snapshot/i)).not.toBeInTheDocument()
    expect(screen.queryByText('Набор фактических контрактов')).not.toBeInTheDocument()
  })

  it('searches eligible targets by name and collection and submits a keyboard selection', async () => {
    const dragon = { ...outputSkin, name: 'AWP | Dragon Lore', collection_name: 'Cobblestone Collection' }
    const elite = { ...stattrakTarget, name: 'AK-47 | Élite Build', collection_name: 'Chroma Collection' }
    const searchCatalog = { ...catalog, skins: [
      ...catalog.skins.filter(skin => skin.id !== outputSkin.id), dragon, stattrakInput, elite,
    ] }
    mockBackend(undefined, searchCatalog)
    render(<App />)
    const search = await screen.findByRole('combobox', { name: 'Целевой скин' })

    fireEvent.focus(search)
    fireEvent.keyDown(search, { key: 'ArrowDown' })
    const firstOption = screen.getByRole('option', { name: /AK-47 \| Élite Build/ })
    expect(search).toHaveAttribute('aria-activedescendant', firstOption.id)
    fireEvent.keyDown(search, { key: 'ArrowDown' })
    expect(search).toHaveAttribute('aria-activedescendant', screen.getByRole('option', { name: /Dragon Lore/ }).id)

    fireEvent.change(search, { target: { value: 'AWP lore' } })
    expect(within(screen.getByRole('listbox')).getAllByRole('option')).toHaveLength(1)
    fireEvent.change(search, { target: { value: 'ak47 elite' } })
    expect(within(screen.getByRole('listbox')).getAllByRole('option')).toHaveLength(1)
    expect(screen.getByRole('option', { name: /AK-47 \| Élite Build/ })).toBeInTheDocument()
    fireEvent.change(search, { target: { value: 'chroma' } })
    expect(within(screen.getByRole('listbox')).getAllByRole('option')).toHaveLength(1)
    fireEvent.blur(search)
    expect(search).toHaveValue('chroma')
    expect(screen.getByText(/Выберите скин из списка/)).toBeInTheDocument()
    const submit = screen.getByRole('button', { name: submitPlanName }) as HTMLButtonElement
    expect(submit).toBeDisabled()
    fireEvent.submit(submit.form!)
    expect(invokeMock).not.toHaveBeenCalledWith('plan_contract', expect.anything())

    fireEvent.focus(search)
    fireEvent.keyDown(search, { key: 'Enter' })
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    expect(search).toHaveValue(elite.name)
    expect(invokeMock).not.toHaveBeenCalledWith('plan_contract', expect.anything())

    fireEvent.click(screen.getByRole('button', { name: submitPlanName }))
    await screen.findByRole('button', { name: openPlanName })
    expect(invokeMock).toHaveBeenCalledWith('plan_contract', expect.objectContaining({
      request: expect.objectContaining({ target_skin_id: elite.id }),
    }))
  })

  it('clears and cancels a search without disturbing a computed plan', async () => {
    render(<App />)
    fireEvent.click(await screen.findByRole('button', { name: submitPlanName }))
    const openPlan = await screen.findByRole('button', { name: openPlanName })
    const search = screen.getByRole('combobox', { name: 'Целевой скин' })

    fireEvent.change(search, { target: { value: 'missing skin' } })
    expect(screen.getByText(/Совпадений нет/)).toBeInTheDocument()
    fireEvent.keyDown(search, { key: 'Enter' })
    expect(openPlan).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Очистить запрос' }))
    expect(screen.getByRole('option', { name: /Output/ })).toBeInTheDocument()
    fireEvent.keyDown(search, { key: 'Escape' })

    expect(search).toHaveValue(outputSkin.name)
    expect(search).toHaveAttribute('aria-expanded', 'false')
    expect(openPlan).toBeInTheDocument()
  })

  it('offers only inputs whose collection has an outcome at the next rarity', async () => {
    await openSimulator()

    const choices = within(screen.getByLabelText('Предмет 1'))
    expect(choices.getByRole('option', { name: /Other rarity/i })).toBeInTheDocument()
    expect(choices.queryByRole('option', { name: /Dead end/i })).not.toBeInTheDocument()
    selectItem(7)
    expect(choices.getByRole('option', { name: /Alternate input/i })).toBeInTheDocument()
    expect(choices.queryByRole('option', { name: /Other rarity/i })).not.toBeInTheDocument()
  })

  it('offers reachable StatTrak targets and preserves separate planner drafts', async () => {
    mockBackend(undefined, variantCatalog, stattrakPlan)
    render(<App />)
    const submit = await screen.findByRole('button', { name: submitPlanName })
    const target = () => screen.getByRole('combobox', { name: 'Целевой скин' })
    const addOwned = screen.getByRole('button', { name: '+ Добавить предмет' })
    expect(target()).toHaveValue(outputSkin.name)
    expect(screen.getByRole('option', { name: 'StatTrak™' })).toBeEnabled()

    fireEvent.click(addOwned)
    fireEvent.change(screen.getByLabelText('Float своего предмета 1'), { target: { value: '0.12' } })
    selectVariant('stattrak')
    expect(target()).toHaveValue(stattrakTarget.name)
    fireEvent.focus(target())
    const targets = screen.getByRole('listbox', { name: 'Доступные целевые скины' })
    expect(within(targets).getAllByRole('option')).toHaveLength(1)
    expect(within(targets).getByRole('option', { name: /Supported target/i })).toBeInTheDocument()
    fireEvent.keyDown(target(), { key: 'Escape' })
    expect(screen.queryByLabelText('Float своего предмета 1')).not.toBeInTheDocument()
    expect(screen.getByText('Предметы из других коллекций или другого типа сохранены.')).toBeInTheDocument()

    fireEvent.click(addOwned)
    const owned = screen.getByLabelText('Уже есть предмет 1')
    expect(owned).toHaveValue(stattrakInput.id)
    expect(within(owned).getAllByRole('option')).toHaveLength(1)
    fireEvent.change(screen.getByLabelText('Float своего предмета 1'), { target: { value: '0.16' } })
    fireEvent.click(submit)
    await screen.findByRole('button', { name: openPlanName })
    expect(invokeMock).toHaveBeenCalledWith('plan_contract', {
      request: {
        target_skin_id: stattrakTarget.id,
        target: { mode: 'exact', value: 0.15 },
        stattrak: true,
        delta: 0.0001,
        priority: 'cheapest',
        owned_inputs: [{ skin_id: stattrakInput.id, float_value: 0.16 }],
      },
    })

    selectVariant('normal')
    expect(target()).toHaveValue(outputSkin.name)
    expect(screen.getByLabelText('Уже есть предмет 1')).toHaveValue(inputSkin.id)
    expect(screen.getByLabelText('Float своего предмета 1')).toHaveValue('0.12')
    expect(screen.queryByRole('button', { name: openPlanName })).not.toBeInTheDocument()
    selectVariant('stattrak')
    expect(screen.getByLabelText('Float своего предмета 1')).toHaveValue('0.16')
  })

  it('previews StatTrak inputs with compatible outcomes and restores the normal inventory on return', async () => {
    mockBackend(undefined, variantCatalog)
    await openSimulator()
    selectItem(2)
    enterFloat(2, '0.2')
    await runDebouncedRequests()
    expect(screen.getByRole('heading', { name: partialHeading })).toBeInTheDocument()

    selectVariant('stattrak')
    expect(screen.queryByRole('heading', { name: partialHeading })).not.toBeInTheDocument()
    expect(screen.getByLabelText('Предмет 2')).toHaveValue('')
    expect(screen.getByText(/Предметы другого типа сохранены/)).toBeInTheDocument()
    const choices = within(screen.getByLabelText('Предмет 7'))
    expect(choices.getAllByRole('option').map(option => option.getAttribute('value'))).toEqual(['', stattrakInput.id])
    selectItem(7, stattrakInput.id)
    await runDebouncedRequests()
    expect(invokeMock).toHaveBeenCalledWith('preview_partial_contract', {
      request: {
        stattrak: true,
        inputs: Array.from({ length: 10 }, (_, index) => index === 6 ? { skin_id: stattrakInput.id } : null),
      },
    })

    selectVariant('normal')
    expect(screen.getByLabelText('Предмет 2')).toHaveValue(inputSkin.id)
    expect(screen.getByLabelText('Float предмета 2')).toHaveValue('0.2')
    expect(screen.getByLabelText('Предмет 7')).toHaveValue('')
  })

  it('previews a sparse contract in slot order and recovers from invalid float text', async () => {
    await openSimulator()
    const inputs = Array.from({ length: 10 }, (_, index) => index === 6 ? { skin_id: 'input' } : null)

    selectItem(7)
    await runDebouncedRequests()
    expect(invokeMock).toHaveBeenCalledWith('preview_partial_contract', { request: { stattrak: false, inputs } })
    expect(screen.getByText('10.00% — 100.00%')).toBeInTheDocument()

    enterFloat(7, 'abc')
    expect(screen.getByRole('alert')).toHaveTextContent(/число/i)
    expect(screen.queryByRole('heading', { name: partialHeading })).not.toBeInTheDocument()
    invokeMock.mockClear()
    await runDebouncedRequests()
    expect(invokeMock).not.toHaveBeenCalled()

    enterFloat(7, '0.02142857')
    await runDebouncedRequests()
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    expect(screen.getByRole('heading', { name: partialHeading })).toBeInTheDocument()
    expect(invokeMock).toHaveBeenCalledExactlyOnceWith('preview_partial_contract', {
      request: { stattrak: false, inputs: inputs.map(input => input && { ...input, float_value: 0.02142857 }) },
    })
  })

  it('switches from partial preview to full analysis only with ten finite floats', async () => {
    await openSimulator()
    fillContract(9)
    await runDebouncedRequests()
    expect(invokeMock).not.toHaveBeenCalledWith('analyze_contract', expect.anything())
    expect(screen.getByRole('heading', { name: partialHeading })).toBeInTheDocument()

    enterFloat(10, 'Infinity')
    await runDebouncedRequests()
    expect(invokeMock).not.toHaveBeenCalledWith('analyze_contract', expect.anything())
    invokeMock.mockClear()

    enterFloat(10, '0')
    await runDebouncedRequests()
    expect(invokeMock).toHaveBeenCalledExactlyOnceWith('analyze_contract', {
      request: {
        contract_size: 10,
        stattrak: false,
        inputs: Array.from({ length: 10 }, (_, index) => ({ skin_id: 'input', float_value: index === 9 ? 0 : 0.02142857 })),
      },
    })
    expect(screen.getByText(fullResult)).toBeInTheDocument()
    expect(screen.queryByRole('heading', { name: partialHeading })).not.toBeInTheDocument()

    enterFloat(10, '')
    await runDebouncedRequests()
    expect(screen.queryByText(fullResult)).not.toBeInTheDocument()
    expect(screen.getByRole('heading', { name: partialHeading })).toBeInTheDocument()
  })

  describe.each(['edit', 'reset', 'mode change', 'variant change'] as const)('after a simulator %s', (change) => {
    it.each(['success', 'error'] as const)('ignores a deferred analysis %s', async (outcome) => {
      const error = 'Просроченная ошибка анализа'
      let settle!: () => void
      const request = new Promise<typeof simulation>((resolve, reject) => {
        settle = () => {
          if (outcome === 'success') resolve(simulation)
          else reject(new Error(error))
        }
      })
      mockBackend(() => request, variantCatalog)
      await openSimulator()
      fillContract()
      await runDebouncedRequests()
      expect(invokeMock).toHaveBeenCalledWith('analyze_contract', expect.anything())

      if (change === 'edit') enterFloat(10, '0.25')
      if (change === 'reset') fireEvent.click(screen.getByRole('button', { name: 'Начать другой контракт' }))
      if (change === 'mode change') fireEvent.click(screen.getByRole('button', { name: 'Подбор' }))
      if (change === 'variant change') selectVariant('stattrak')

      await act(async () => { settle() })

      if (change === 'mode change') {
        expect(screen.queryByText(error)).not.toBeInTheDocument()
        fireEvent.click(screen.getByRole('button', { name: openSimulatorName }))
      }
      expect(screen.queryByText(fullResult)).not.toBeInTheDocument()
      expect(screen.queryByText(error)).not.toBeInTheDocument()
    })
  })

  it('plans with a maximum float and rechecks the original ten slots in the simulator', async () => {
    render(<App />)
    const submit = await screen.findByRole('button', { name: 'Подобрать предметы' })
    expect(screen.getByRole('option', { name: 'Не выше' })).toHaveValue('maximum')
    expect(screen.queryByLabelText(/бюджет/i)).not.toBeInTheDocument()
    fireEvent.change(screen.getByLabelText('Целевой float'), { target: { value: '0.2' } })
    fireEvent.change(screen.getByLabelText('Тип цели'), { target: { value: 'maximum' } })
    fireEvent.click(submit)

    const openPlan = await screen.findByRole('button', { name: 'Открыть в симуляторе' })
    const planCall = invokeMock.mock.calls.find(([command]) => command === 'plan_contract')
    expect(planCall?.[1].request).toMatchObject({ target_skin_id: outputSkin.id, target: { mode: 'maximum', value: 0.2 }, stattrak: false })
    expect(planCall?.[1].request).not.toHaveProperty('budget_cents')

    vi.useFakeTimers()
    invokeMock.mockClear()
    fireEvent.click(openPlan)
    for (const item of plan.selected_inputs) {
      expect(screen.getByLabelText(`Предмет ${item.slot}`)).toHaveValue(item.skin_id)
      expect(screen.getByLabelText(`Float предмета ${item.slot}`)).toHaveValue(String(item.float_value.value))
    }

    await runDebouncedRequests()
    expect(invokeMock).toHaveBeenCalledExactlyOnceWith('analyze_contract', {
      request: {
        contract_size: 10,
        stattrak: false,
        inputs: plan.selected_inputs.map(item => ({ skin_id: item.skin_id, float_value: item.float_value.value })),
      },
    })
    expect(screen.getByText(fullResult)).toBeInTheDocument()
  })

  it('opens a StatTrak plan as an exact StatTrak analysis in original slot order', async () => {
    mockBackend(undefined, variantCatalog, stattrakPlan)
    render(<App />)
    const submit = await screen.findByRole('button', { name: submitPlanName })
    selectVariant('stattrak')
    fireEvent.click(submit)
    const openPlan = await screen.findByRole('button', { name: openPlanName })

    vi.useFakeTimers()
    invokeMock.mockClear()
    fireEvent.click(openPlan)
    expect(screen.getByRole('combobox', { name: 'Тип предметов' })).toHaveValue('stattrak')
    const inputs = stattrakPlan.selected_inputs.map(item => {
      expect(screen.getByLabelText(`Предмет ${item.slot}`)).toHaveValue(item.skin_id)
      expect(screen.getByLabelText(`Float предмета ${item.slot}`)).toHaveValue(String(item.float_value.value))
      return { skin_id: item.skin_id, float_value: item.float_value.value }
    })

    await runDebouncedRequests()
    expect(invokeMock).toHaveBeenCalledExactlyOnceWith('analyze_contract', {
      request: { contract_size: 10, stattrak: true, inputs },
    })
    expect(screen.getByText(fullResult)).toBeInTheDocument()
  })

  it.each(['live', 'consent_required', 'error'])('ignores a superseded planner result of %s after a variant change', async (status) => {
    const oldRequest = deferred<typeof plan | typeof livePlan>()
    invokeMock.mockImplementation(async (command: string, args) => {
      if (command === 'get_catalog') return variantCatalog
      if (command === 'plan_contract') return args.request.stattrak ? stattrakPlan : oldRequest.promise
      throw new Error(command)
    })
    render(<App />)
    fireEvent.click(await screen.findByRole('button', { name: submitPlanName }))
    expect(screen.getByRole('button', { name: 'Подбираю комбинацию…' })).toBeDisabled()

    selectVariant('stattrak')
    fireEvent.click(screen.getByRole('button', { name: submitPlanName }))
    await screen.findByRole('button', { name: openPlanName })
    const staleError = 'Предыдущий запрос завершился ошибкой'
    await act(async () => {
      if (status === 'error') oldRequest.reject(new Error(staleError))
      else oldRequest.resolve(status === 'live' ? livePlan : unconfirmedPlan)
    })
    expect(screen.getByRole('heading', { name: stattrakTarget.name })).toBeInTheDocument()
    expect(screen.queryByText(/подтвердите доступ к Steam Market|Цены выбранных лотов|\$9\.99/)).not.toBeInTheDocument()
    expect(screen.queryByText(staleError)).not.toBeInTheDocument()
  })

  it.each(['goal', 'owned input'])('clears pending planner errors after editing the %s', async (change) => {
    const oldRequest = deferred<typeof plan>()
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'get_catalog') return catalog
      if (command === 'plan_contract') return oldRequest.promise
      throw new Error(command)
    })
    render(<App />)
    fireEvent.click(await screen.findByRole('button', { name: submitPlanName }))
    if (change === 'goal') {
      fireEvent.change(screen.getByLabelText('Целевой float'), { target: { value: '0.25' } })
    } else {
      fireEvent.click(screen.getByRole('button', { name: '+ Добавить предмет' }))
    }
    expect(screen.getByRole('button', { name: submitPlanName })).toBeEnabled()
    await act(async () => { oldRequest.reject(new Error('Устаревшая ошибка плана')) })
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })

  it('clears the consent status on acknowledgement and ignores a price from before disabling Market', async () => {
    desktop.enabled = true
    const acknowledgement = deferred<{ marketEnabled: boolean; liveMarketNoticeAcknowledged: boolean }>()
    const pricedRequest = deferred<typeof livePlan>()
    invokeMock.mockImplementation(async (command: string) => {
      if (command === 'get_catalog') return catalog
      if (command === 'get_settings') return { marketEnabled: true, liveMarketNoticeAcknowledged: false }
      if (command === 'acknowledge_live_market_notice') return acknowledgement.promise
      if (command === 'set_market_enabled') return { marketEnabled: false, liveMarketNoticeAcknowledged: true }
      if (command === 'plan_contract') {
        const acknowledged = invokeMock.mock.calls.some(([name]) => name === 'acknowledge_live_market_notice')
        return acknowledged ? pricedRequest.promise : unconfirmedPlan
      }
      throw new Error(command)
    })
    render(<App />)
    fireEvent.click(await screen.findByRole('button', { name: submitPlanName }))
    expect(await screen.findByText(/подтвердите доступ к Steam Market/)).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Настройки Steam Market' }))
    const acknowledge = screen.getByRole('button', { name: 'Понимаю, включить live Market' })

    fireEvent.click(acknowledge)
    expect(screen.queryByText(/подтвердите доступ к Steam Market/)).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: submitPlanName })).toBeDisabled()
    await act(async () => { acknowledgement.resolve({ marketEnabled: true, liveMarketNoticeAcknowledged: true }) })
    fireEvent.click(screen.getByRole('button', { name: submitPlanName }))
    fireEvent.click(screen.getByRole('checkbox', { name: 'Получать live-лоты Steam Market' }))
    await act(async () => { pricedRequest.resolve(livePlan) })
    expect(screen.queryByText(/Цены выбранных лотов/)).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: openPlanName })).not.toBeInTheDocument()
  })
})
