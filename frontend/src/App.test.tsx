import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import App from './App'

const { invokeMock } = vi.hoisted(() => ({ invokeMock: vi.fn() }))

vi.mock('@tauri-apps/api/core', () => ({ invoke: invokeMock }))

const skinDefaults = { collection_id: 'test', collection_name: 'Test', min_float: 0, max_float: 1, stattrak_supported: false }
const inputSkin = { ...skinDefaults, id: 'input', name: 'Input', rarity: 'classified' }
const alternateSkin = { ...inputSkin, id: 'alternate', name: 'Alternate input', min_float: 0.06, max_float: 0.8 }
const outputSkin = { ...skinDefaults, id: 'output', name: 'Output', rarity: 'covert' }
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
    skin_id: 'output',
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
    skin_id: 'output',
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

const openSimulatorName = /У меня есть предметы/i
const partialHeading = 'Что уже может выпасть'
const fullResult = 'Средний adjusted float:'

function mockBackend(analyze = async () => simulation) {
  invokeMock.mockImplementation(async (command: string) => {
    if (command === 'get_catalog') return catalog
    if (command === 'preview_partial_contract') return partialSimulation
    if (command === 'analyze_contract') return analyze()
    if (command === 'plan_contract') return plan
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

async function runDebouncedRequests() {
  await act(async () => { await vi.advanceTimersByTimeAsync(1000) })
}

beforeEach(() => mockBackend())

afterEach(() => {
  cleanup()
  vi.useRealTimers()
  invokeMock.mockReset()
})

describe('customer interface', () => {
  it('keeps developer implementation details out of the planner', async () => {
    render(<App />)

    expect(await screen.findByRole('heading', { name: 'Что хотите получить?' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Подобрать предметы →' })).toBeInTheDocument()
    expect(screen.queryByText(/Native Rust/i)).not.toBeInTheDocument()
    expect(screen.queryByText(/IEEE-754/i)).not.toBeInTheDocument()
    expect(screen.queryByText(/reverse trade-up planner/i)).not.toBeInTheDocument()
    expect(screen.queryByText(/catalog snapshot/i)).not.toBeInTheDocument()
    expect(screen.queryByText('Набор фактических контрактов')).not.toBeInTheDocument()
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

  describe.each(['edit', 'reset', 'mode change'] as const)('after a simulator %s', (change) => {
    it.each(['success', 'error'] as const)('ignores a deferred analysis %s', async (outcome) => {
      const error = 'Просроченная ошибка анализа'
      let settle!: () => void
      const request = new Promise<typeof simulation>((resolve, reject) => {
        settle = () => {
          if (outcome === 'success') resolve(simulation)
          else reject(new Error(error))
        }
      })
      mockBackend(() => request)
      await openSimulator()
      fillContract()
      await runDebouncedRequests()
      expect(invokeMock).toHaveBeenCalledWith('analyze_contract', expect.anything())

      if (change === 'edit') enterFloat(10, '0.25')
      if (change === 'reset') fireEvent.click(screen.getByRole('button', { name: 'Начать другой контракт' }))
      if (change === 'mode change') fireEvent.click(screen.getByRole('button', { name: /Хочу получить/i }))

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
    const submit = await screen.findByRole('button', { name: 'Подобрать предметы →' })
    expect(screen.getByRole('option', { name: 'Не выше' })).toHaveValue('maximum')
    expect(screen.queryByLabelText(/бюджет/i)).not.toBeInTheDocument()
    fireEvent.change(screen.getByLabelText('Target float'), { target: { value: '0.2' } })
    fireEvent.change(screen.getByLabelText('Тип цели'), { target: { value: 'maximum' } })
    fireEvent.click(submit)

    const openPlan = await screen.findByRole('button', { name: 'Открыть в симуляторе' })
    const planCall = invokeMock.mock.calls.find(([command]) => command === 'plan_contract')
    expect(planCall?.[1].request).toMatchObject({ target_skin_id: 'output', target: { mode: 'maximum', value: 0.2 } })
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
})
