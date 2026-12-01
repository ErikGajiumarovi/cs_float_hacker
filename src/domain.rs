use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::catalog::Catalog;

const WEAR_BOUNDARIES: [(f32, &str); 4] = [
    (0.07, "Minimal Wear"),
    (0.15, "Field-Tested"),
    (0.38, "Well-Worn"),
    (0.45, "Battle-Scarred"),
];

#[derive(Debug, Error)]
pub enum PlannerError {
    #[error("{0}")]
    Validation(String),
    #[error("internal catalog error: {0}")]
    Catalog(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rarity {
    Consumer,
    Industrial,
    MilSpec,
    Restricted,
    Classified,
    Covert,
    Extraordinary,
}

impl Rarity {
    pub fn next(self) -> Option<Self> {
        match self {
            Self::Consumer => Some(Self::Industrial),
            Self::Industrial => Some(Self::MilSpec),
            Self::MilSpec => Some(Self::Restricted),
            Self::Restricted => Some(Self::Classified),
            Self::Classified => Some(Self::Covert),
            Self::Covert | Self::Extraordinary => None,
        }
    }

    pub fn previous(self) -> Option<Self> {
        match self {
            Self::Industrial => Some(Self::Consumer),
            Self::MilSpec => Some(Self::Industrial),
            Self::Restricted => Some(Self::MilSpec),
            Self::Classified => Some(Self::Restricted),
            Self::Covert => Some(Self::Classified),
            Self::Consumer | Self::Extraordinary => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Skin {
    pub id: String,
    pub name: String,
    pub collection_id: String,
    pub collection_name: String,
    pub rarity: Rarity,
    pub min_float: f32,
    pub max_float: f32,
    pub stattrak_supported: bool,
    #[serde(default)]
    pub def_index: Option<u32>,
    #[serde(default)]
    pub paint_index: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FixtureListing {
    pub id: String,
    pub skin_id: String,
    pub float_value: f32,
    pub price_cents: u64,
    pub market_url: String,
    pub source: String,
    #[serde(default)]
    pub inspect_link: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Float32Value {
    pub value: f32,
    pub bits: u32,
    pub display: String,
}

impl Float32Value {
    pub fn new(value: f32) -> Self {
        Self {
            value,
            bits: value.to_bits(),
            display: format!("{value:.9}"),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WearInfo {
    pub name: &'static str,
    pub distance_to_nearest_boundary: Float32Value,
    pub nearest_boundary: Float32Value,
    pub near_boundary: bool,
}

pub fn wear_info(value: f32) -> WearInfo {
    let name = if value < 0.07 {
        "Factory New"
    } else if value < 0.15 {
        "Minimal Wear"
    } else if value < 0.38 {
        "Field-Tested"
    } else if value < 0.45 {
        "Well-Worn"
    } else {
        "Battle-Scarred"
    };

    let (boundary, distance) = WEAR_BOUNDARIES
        .iter()
        .map(|(boundary, _)| (*boundary, f32_abs(f32_sub(value, *boundary))))
        .min_by(|(_, left), (_, right)| left.total_cmp(right))
        .unwrap_or((0.0, 0.0));

    WearInfo {
        name,
        distance_to_nearest_boundary: Float32Value::new(distance),
        nearest_boundary: Float32Value::new(boundary),
        near_boundary: distance <= 0.000_01,
    }
}

// These small operations intentionally keep each mathematical stage as f32.
// Do not replace them with f64 math followed by a final cast: that diverges at
// contract boundaries from the behavior validated against FloatJitsu.
#[inline(never)]
pub fn f32_add(left: f32, right: f32) -> f32 {
    f32::from_bits((left + right).to_bits())
}

#[inline(never)]
pub fn f32_sub(left: f32, right: f32) -> f32 {
    f32::from_bits((left - right).to_bits())
}

#[inline(never)]
pub fn f32_mul(left: f32, right: f32) -> f32 {
    f32::from_bits((left * right).to_bits())
}

#[inline(never)]
pub fn f32_div(left: f32, right: f32) -> f32 {
    f32::from_bits((left / right).to_bits())
}

#[inline(never)]
pub fn f32_abs(value: f32) -> f32 {
    f32::from_bits(value.abs().to_bits())
}

pub fn adjusted_float(raw: f32, skin: &Skin) -> Result<f32, PlannerError> {
    if !raw.is_finite() {
        return Err(PlannerError::Validation(format!(
            "float for {} must be finite",
            skin.name
        )));
    }
    if raw < skin.min_float || raw > skin.max_float {
        return Err(PlannerError::Validation(format!(
            "float {raw:.9} is outside {} cap [{:.9}, {:.9}]",
            skin.name, skin.min_float, skin.max_float
        )));
    }
    let numerator = f32_sub(raw, skin.min_float);
    let denominator = f32_sub(skin.max_float, skin.min_float);
    if denominator <= 0.0 {
        return Err(PlannerError::Catalog(format!(
            "{} has an invalid float cap",
            skin.name
        )));
    }
    Ok(f32_div(numerator, denominator))
}

pub fn output_float(average_adjusted: f32, skin: &Skin) -> f32 {
    let span = f32_sub(skin.max_float, skin.min_float);
    let scaled = f32_mul(average_adjusted, span);
    f32_add(skin.min_float, scaled)
}

pub fn average_adjusted(values: impl IntoIterator<Item = f32>, count: usize) -> f32 {
    let sum = values.into_iter().fold(0.0_f32, f32_add);
    f32_div(sum, count as f32)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct InputRequest {
    pub skin_id: String,
    pub float_value: f32,
    #[serde(default)]
    pub inspect_link: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AnalyzeRequest {
    pub contract_size: usize,
    #[serde(default)]
    pub stattrak: bool,
    pub inputs: Vec<InputRequest>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PartialInputRequest {
    pub skin_id: String,
    #[serde(default)]
    pub float_value: Option<f32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PartialAnalyzeRequest {
    #[serde(default)]
    pub stattrak: bool,
    pub inputs: Vec<Option<PartialInputRequest>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InputAnalysis {
    pub slot: usize,
    pub skin_id: String,
    pub skin_name: String,
    pub collection_name: String,
    pub rarity: Rarity,
    pub raw_float: Float32Value,
    pub adjusted_float: Float32Value,
    pub inspect_link_supplied: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutcomeAnalysis {
    pub skin_id: String,
    pub skin_name: String,
    pub collection_name: String,
    pub probability: f32,
    pub probability_percent: String,
    pub predicted_float: Float32Value,
    pub wear: WearInfo,
}

#[derive(Debug, Clone, Serialize)]
pub struct AnalyzeResponse {
    pub valid: bool,
    pub contract_size: usize,
    pub input_rarity: Rarity,
    pub average_adjusted: Float32Value,
    pub inputs: Vec<InputAnalysis>,
    pub outcomes: Vec<OutcomeAnalysis>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartialOutcomeAnalysis {
    pub skin_id: String,
    pub skin_name: String,
    pub collection_name: String,
    pub known_inputs_from_collection: usize,
    /// Bounds across all eligible choices for the unselected slots.
    pub probability_min: f32,
    pub probability_max: f32,
    pub predicted_float_min: Float32Value,
    pub predicted_float_max: Float32Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartialAnalyzeResponse {
    pub input_rarity: Rarity,
    pub selected_slots: usize,
    pub floats_specified: usize,
    pub remaining_float_slots: usize,
    pub outcomes: Vec<PartialOutcomeAnalysis>,
}

#[derive(Debug, Clone)]
struct ResolvedInput<'a> {
    skin: &'a Skin,
    float_value: f32,
    inspect_link_supplied: bool,
}

fn resolve_input_skin<'a>(
    catalog: &'a Catalog,
    skin_id: &str,
    stattrak: bool,
) -> Result<&'a Skin, PlannerError> {
    let skin = catalog
        .skin(skin_id)
        .ok_or_else(|| PlannerError::Validation(format!("unknown skin_id: {skin_id}")))?;
    if stattrak && !skin.stattrak_supported {
        return Err(PlannerError::Validation(format!(
            "{} has no StatTrak variant in the catalog",
            skin.name
        )));
    }
    Ok(skin)
}

fn resolve_inputs<'a>(
    catalog: &'a Catalog,
    request: &[InputRequest],
    stattrak: bool,
) -> Result<Vec<ResolvedInput<'a>>, PlannerError> {
    request
        .iter()
        .map(|input| {
            let skin = resolve_input_skin(catalog, &input.skin_id, stattrak)?;
            adjusted_float(input.float_value, skin)?;
            Ok(ResolvedInput {
                skin,
                float_value: input.float_value,
                inspect_link_supplied: input.inspect_link.is_some(),
            })
        })
        .collect()
}

struct CollectionOutcome<'a> {
    skin: &'a Skin,
    collection_inputs: usize,
    pool_size: usize,
}

fn contract_outcomes<'a>(
    catalog: &'a Catalog,
    collection_counts: BTreeMap<&str, usize>,
    output_rarity: Rarity,
    stattrak: bool,
) -> Result<Vec<CollectionOutcome<'a>>, PlannerError> {
    let mut outcomes = Vec::new();
    for (collection_id, count) in collection_counts {
        let mut possible = catalog.outcomes_for_collection(collection_id, output_rarity);
        possible.retain(|skin| !stattrak || skin.stattrak_supported);
        let pool_size = possible.len();
        if pool_size == 0 {
            return Err(PlannerError::Validation(format!(
                "collection {collection_id} has no {:?} outcome for this trade-up",
                output_rarity
            )));
        }
        for skin in possible {
            outcomes.push(CollectionOutcome {
                skin,
                collection_inputs: count,
                pool_size,
            });
        }
    }
    outcomes.sort_unstable_by(|left, right| left.skin.id.cmp(&right.skin.id));
    Ok(outcomes)
}

fn outcome_probability(collection_inputs: usize, total_inputs: usize, outcomes: usize) -> f32 {
    (collection_inputs as f32 / total_inputs as f32) / outcomes as f32
}

/// Previews the float and probability bounds for a partially filled 10-item
/// contract. An unknown float spans the adjusted-float interval [0, 1].
pub fn preview_partial_contract(
    catalog: &Catalog,
    mut request: PartialAnalyzeRequest,
) -> Result<PartialAnalyzeResponse, PlannerError> {
    const CONTRACT_SIZE: usize = 10;
    if request.inputs.len() > CONTRACT_SIZE {
        return Err(PlannerError::Validation(
            "a preview accepts at most 10 contract slots".to_owned(),
        ));
    }
    request.inputs.resize_with(CONTRACT_SIZE, || None);

    let mut first_skin = None;
    let mut min_sum = 0.0_f32;
    let mut max_sum = 0.0_f32;
    let mut floats_specified = 0;
    let mut collection_counts = BTreeMap::<&str, usize>::new();
    for input in &request.inputs {
        let adjusted = if let Some(input) = input {
            let skin = resolve_input_skin(catalog, &input.skin_id, request.stattrak)?;
            let adjusted = input
                .float_value
                .map(|value| adjusted_float(value, skin))
                .transpose()?;
            if first_skin.get_or_insert(skin).rarity != skin.rarity {
                return Err(PlannerError::Validation(
                    "all selected contract inputs must have the same rarity".to_owned(),
                ));
            }
            *collection_counts
                .entry(skin.collection_id.as_str())
                .or_default() += 1;
            adjusted
        } else {
            None
        };
        floats_specified += usize::from(adjusted.is_some());
        min_sum = f32_add(min_sum, adjusted.unwrap_or(0.0));
        max_sum = f32_add(max_sum, adjusted.unwrap_or(1.0));
    }
    let Some(first_skin) = first_skin else {
        return Err(PlannerError::Validation(
            "choose at least one contract input for a preview".to_owned(),
        ));
    };
    let input_rarity = first_skin.rarity;
    let output_rarity = input_rarity.next().ok_or_else(|| {
        PlannerError::Validation(
            "this input rarity has no standard 10-item trade-up tier".to_owned(),
        )
    })?;

    let selected_slots = collection_counts.values().sum::<usize>();
    let remaining_skin_slots = CONTRACT_SIZE - selected_slots;
    let min_average = f32_div(min_sum, CONTRACT_SIZE as f32);
    let max_average = f32_div(max_sum, CONTRACT_SIZE as f32);
    let single_collection = remaining_skin_slots > 0
        && collection_counts.len() == 1
        && !catalog.has_other_trade_up_collection(first_skin, output_rarity, request.stattrak);

    let outcomes = contract_outcomes(catalog, collection_counts, output_rarity, request.stattrak)?;
    Ok(PartialAnalyzeResponse {
        input_rarity,
        selected_slots,
        floats_specified,
        remaining_float_slots: CONTRACT_SIZE - floats_specified,
        outcomes: outcomes
            .into_iter()
            .map(|outcome| {
                let skin = outcome.skin;
                let known_inputs_from_collection = outcome.collection_inputs;
                let max_collection_inputs = known_inputs_from_collection + remaining_skin_slots;
                let min_collection_inputs = if single_collection {
                    max_collection_inputs
                } else {
                    known_inputs_from_collection
                };
                PartialOutcomeAnalysis {
                    skin_id: skin.id.clone(),
                    skin_name: skin.name.clone(),
                    collection_name: skin.collection_name.clone(),
                    known_inputs_from_collection,
                    probability_min: outcome_probability(
                        min_collection_inputs,
                        CONTRACT_SIZE,
                        outcome.pool_size,
                    ),
                    probability_max: outcome_probability(
                        max_collection_inputs,
                        CONTRACT_SIZE,
                        outcome.pool_size,
                    ),
                    predicted_float_min: Float32Value::new(output_float(min_average, skin)),
                    predicted_float_max: Float32Value::new(output_float(max_average, skin)),
                }
            })
            .collect(),
    })
}

pub fn analyze_contract(
    catalog: &Catalog,
    request: AnalyzeRequest,
) -> Result<AnalyzeResponse, PlannerError> {
    if !matches!(request.contract_size, 5 | 10) {
        return Err(PlannerError::Validation(
            "contract_size must be either 5 or 10".to_owned(),
        ));
    }
    if request.inputs.len() != request.contract_size {
        return Err(PlannerError::Validation(format!(
            "contract requires exactly {} inputs, received {}",
            request.contract_size,
            request.inputs.len()
        )));
    }
    if request.contract_size == 5 {
        return Err(PlannerError::Validation(
            "5 Covert → knife/gloves is recognized, but this MVP catalog intentionally has no fabricated unusual/loot outcome pool yet".to_owned(),
        ));
    }

    let inputs = resolve_inputs(catalog, &request.inputs, request.stattrak)?;
    let input_rarity = inputs
        .first()
        .map(|input| input.skin.rarity)
        .ok_or_else(|| PlannerError::Validation("contract has no inputs".to_owned()))?;
    if inputs.iter().any(|input| input.skin.rarity != input_rarity) {
        return Err(PlannerError::Validation(
            "all contract inputs must have the same rarity".to_owned(),
        ));
    }
    let Some(output_rarity) = input_rarity.next() else {
        return Err(PlannerError::Validation(
            "this input rarity has no standard 10-item trade-up tier".to_owned(),
        ));
    };

    let adjusted: Vec<f32> = inputs
        .iter()
        .map(|input| adjusted_float(input.float_value, input.skin))
        .collect::<Result<_, _>>()?;
    let average = average_adjusted(adjusted.iter().copied(), inputs.len());

    let mut collection_counts = BTreeMap::<&str, usize>::new();
    for input in &inputs {
        *collection_counts
            .entry(input.skin.collection_id.as_str())
            .or_default() += 1;
    }

    let analyzed_outcomes =
        contract_outcomes(catalog, collection_counts, output_rarity, request.stattrak)?
            .into_iter()
            .map(|outcome| {
                let skin = outcome.skin;
                let probability =
                    outcome_probability(outcome.collection_inputs, inputs.len(), outcome.pool_size);
                let predicted = output_float(average, skin);
                OutcomeAnalysis {
                    skin_id: skin.id.clone(),
                    skin_name: skin.name.clone(),
                    collection_name: skin.collection_name.clone(),
                    probability,
                    probability_percent: format!("{:.2}%", probability * 100.0),
                    predicted_float: Float32Value::new(predicted),
                    wear: wear_info(predicted),
                }
            })
            .collect();

    Ok(AnalyzeResponse {
        valid: true,
        contract_size: request.contract_size,
        input_rarity,
        average_adjusted: Float32Value::new(average),
        inputs: inputs
            .iter()
            .zip(adjusted)
            .enumerate()
            .map(|(index, (input, adjusted_float))| InputAnalysis {
                slot: index + 1,
                skin_id: input.skin.id.clone(),
                skin_name: input.skin.name.clone(),
                collection_name: input.skin.collection_name.clone(),
                rarity: input.skin.rarity,
                raw_float: Float32Value::new(input.float_value),
                adjusted_float: Float32Value::new(adjusted_float),
                inspect_link_supplied: input.inspect_link_supplied,
            })
            .collect(),
        outcomes: analyzed_outcomes,
        warnings: vec![
            "Вычисления выполняются нативным Rust-ядром как последовательные IEEE-754 float32; bits сохранены в ответе.".to_owned(),
            "Порядок слотов сохранён. Его влияние на граничные реальные крафты пока считается непроверенной гипотезой.".to_owned(),
        ],
    })
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TargetConstraint {
    Exact { value: f32 },
    Maximum { value: f32 },
    Range { min: f32, max: f32 },
}

impl TargetConstraint {
    fn requested_bounds(
        &self,
        delta: f32,
        cap_min: f32,
        cap_max: f32,
    ) -> Result<(f32, f32, f32), PlannerError> {
        if !delta.is_finite() || delta < 0.0 {
            return Err(PlannerError::Validation(
                "delta must be a finite non-negative float".to_owned(),
            ));
        }
        let (low, high, center) = match *self {
            Self::Exact { value } => (f32_sub(value, delta), f32_add(value, delta), value),
            Self::Maximum { value } => (cap_min, f32_add(value, delta), value),
            Self::Range { min, max } => {
                if min > max {
                    return Err(PlannerError::Validation(
                        "target range min must not exceed max".to_owned(),
                    ));
                }
                (
                    f32_sub(min, delta),
                    f32_add(max, delta),
                    f32_div(f32_add(min, max), 2.0),
                )
            }
        };
        if !low.is_finite() || !high.is_finite() || !center.is_finite() {
            return Err(PlannerError::Validation(
                "target constraint must contain finite floats".to_owned(),
            ));
        }
        Ok((
            low.max(cap_min),
            high.min(cap_max),
            center.clamp(cap_min, cap_max),
        ))
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlanningPriority {
    #[default]
    Cheapest,
    Closest,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlanRequest {
    pub target_skin_id: String,
    pub target: TargetConstraint,
    #[serde(default = "default_delta")]
    pub delta: f32,
    #[serde(default)]
    pub stattrak: bool,
    #[serde(default)]
    pub owned_inputs: Vec<InputRequest>,
    #[serde(default)]
    pub priority: PlanningPriority,
    #[serde(default)]
    pub listing_limit: Option<usize>,
}

fn default_delta() -> f32 {
    0.0001
}

#[derive(Debug, Clone, Serialize)]
pub struct PlannedListing {
    pub slot: usize,
    pub listing_id: Option<String>,
    pub source: String,
    pub skin_id: String,
    pub skin_name: String,
    pub float_value: Float32Value,
    pub adjusted_float: Float32Value,
    pub price_cents: Option<u64>,
    pub market_url: Option<String>,
    pub inspect_link: Option<String>,
    pub owned: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanResponse {
    pub status: String,
    pub message: String,
    pub target_skin: Skin,
    pub target_adjusted: Float32Value,
    pub acceptable_output_range: [Float32Value; 2],
    pub contract_size: usize,
    pub target_probability: String,
    pub candidate_input_skins: Vec<Skin>,
    pub selected_inputs: Vec<PlannedListing>,
    pub total_price_cents: u64,
    pub pricing_available: bool,
    pub predicted_target_float: Float32Value,
    pub target_distance: Float32Value,
    pub target_wear: WearInfo,
    pub all_outcomes: Vec<OutcomeAnalysis>,
    pub optimizer: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
struct Candidate<'a> {
    listing: &'a FixtureListing,
    skin: &'a Skin,
    adjusted: f32,
}

#[derive(Debug, Clone)]
struct ChosenPlan<'a> {
    candidates: Vec<&'a Candidate<'a>>,
    predicted: f32,
    total_price_cents: u64,
    within_target: bool,
    distance: f32,
}

const BEAM_WIDTH: usize = 4_096;

#[derive(Debug, Clone)]
struct BeamState<'a> {
    candidates: Vec<&'a Candidate<'a>>,
    adjusted_sum: f32,
    total_price_cents: u64,
}

fn better_choice(
    candidate: &ChosenPlan<'_>,
    current: Option<&ChosenPlan<'_>>,
    priority: &PlanningPriority,
) -> bool {
    let Some(current) = current else {
        return true;
    };
    if candidate.within_target != current.within_target {
        return candidate.within_target;
    }
    let candidate_price_key = candidate.total_price_cents;
    let current_price_key = current.total_price_cents;
    match priority {
        PlanningPriority::Cheapest => {
            if candidate.within_target && current.within_target {
                (candidate_price_key, candidate.distance) < (current_price_key, current.distance)
            } else {
                (candidate.distance, candidate_price_key) < (current.distance, current_price_key)
            }
        }
        PlanningPriority::Closest => {
            (candidate.distance, candidate_price_key) < (current.distance, current_price_key)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn search_combinations<'a>(
    candidates: &'a [Candidate<'a>],
    owned: &[ResolvedInput<'a>],
    required: usize,
    target: &'a Skin,
    acceptable_low: f32,
    acceptable_high: f32,
    target_center: f32,
    priority: &PlanningPriority,
    start: usize,
    selected: &mut Vec<&'a Candidate<'a>>,
    best: &mut Option<ChosenPlan<'a>>,
) {
    if selected.len() == required {
        let total_price_cents = selected
            .iter()
            .map(|candidate| candidate.listing.price_cents)
            .sum();
        let adjusted_values = owned
            .iter()
            .map(|input| {
                adjusted_float(input.float_value, input.skin).expect("validated owned item")
            })
            .chain(selected.iter().map(|candidate| candidate.adjusted));
        let average = average_adjusted(adjusted_values, owned.len() + selected.len());
        let predicted = output_float(average, target);
        let plan = ChosenPlan {
            candidates: selected.clone(),
            predicted,
            total_price_cents,
            within_target: predicted >= acceptable_low && predicted <= acceptable_high,
            distance: f32_abs(f32_sub(predicted, target_center)),
        };
        if better_choice(&plan, best.as_ref(), priority) {
            *best = Some(plan);
        }
        return;
    }

    let needed = required - selected.len();
    for index in start..=candidates.len().saturating_sub(needed) {
        selected.push(&candidates[index]);
        search_combinations(
            candidates,
            owned,
            required,
            target,
            acceptable_low,
            acceptable_high,
            target_center,
            priority,
            index + 1,
            selected,
            best,
        );
        selected.pop();
    }
}

#[allow(clippy::too_many_arguments)]
fn search_combinations_beam<'a>(
    candidates: &'a [Candidate<'a>],
    owned: &[ResolvedInput<'a>],
    required: usize,
    target: &'a Skin,
    target_adjusted: f32,
    acceptable_low: f32,
    acceptable_high: f32,
    target_center: f32,
    priority: &PlanningPriority,
) -> Option<ChosenPlan<'a>> {
    let owned_sum = owned.iter().fold(0.0_f32, |sum, input| {
        f32_add(
            sum,
            adjusted_float(input.float_value, input.skin).expect("validated owned item"),
        )
    });
    let desired_missing_sum = f32_sub(f32_mul(target_adjusted, 10.0), owned_sum);
    let mut levels = (0..=required)
        .map(|_| Vec::<BeamState<'a>>::new())
        .collect::<Vec<_>>();
    levels[0].push(BeamState {
        candidates: Vec::new(),
        adjusted_sum: 0.0,
        total_price_cents: 0,
    });

    for (candidate_index, candidate) in candidates.iter().enumerate() {
        let maximum_count = required.min(candidate_index + 1);
        for count in (1..=maximum_count).rev() {
            let additions = levels[count - 1]
                .iter()
                .filter_map(|state| {
                    let total_price_cents = state
                        .total_price_cents
                        .checked_add(candidate.listing.price_cents)?;
                    let mut chosen = state.candidates.clone();
                    chosen.push(candidate);
                    Some(BeamState {
                        candidates: chosen,
                        adjusted_sum: f32_add(state.adjusted_sum, candidate.adjusted),
                        total_price_cents,
                    })
                })
                .collect::<Vec<_>>();
            levels[count].extend(additions);
            prune_beam_level(&mut levels[count], count, required, desired_missing_sum);
        }
    }

    let mut best = None;
    for state in &levels[required] {
        let average = average_adjusted(
            owned
                .iter()
                .map(|input| {
                    adjusted_float(input.float_value, input.skin).expect("validated owned item")
                })
                .chain(state.candidates.iter().map(|candidate| candidate.adjusted)),
            10,
        );
        let predicted = output_float(average, target);
        let candidate = ChosenPlan {
            candidates: state.candidates.clone(),
            predicted,
            total_price_cents: state.total_price_cents,
            within_target: predicted >= acceptable_low && predicted <= acceptable_high,
            distance: f32_abs(f32_sub(predicted, target_center)),
        };
        if better_choice(&candidate, best.as_ref(), priority) {
            best = Some(candidate);
        }
    }
    best
}

fn prune_beam_level(
    level: &mut Vec<BeamState<'_>>,
    count: usize,
    required: usize,
    desired_missing_sum: f32,
) {
    if level.len() <= BEAM_WIDTH {
        return;
    }
    let expected_partial_sum = f32_mul(desired_missing_sum, f32_div(count as f32, required as f32));
    level.sort_by(|left, right| {
        let left_distance = f32_abs(f32_sub(left.adjusted_sum, expected_partial_sum));
        let right_distance = f32_abs(f32_sub(right.adjusted_sum, expected_partial_sum));
        left_distance
            .total_cmp(&right_distance)
            .then_with(|| left.total_price_cents.cmp(&right.total_price_cents))
            .then_with(|| {
                left.candidates
                    .iter()
                    .map(|candidate| candidate.listing.id.as_str())
                    .cmp(
                        right
                            .candidates
                            .iter()
                            .map(|candidate| candidate.listing.id.as_str()),
                    )
            })
    });
    level.truncate(BEAM_WIDTH);
}

pub fn plan_reverse(catalog: &Catalog, request: PlanRequest) -> Result<PlanResponse, PlannerError> {
    plan_reverse_with_pricing(catalog, &request, true)
}

/// Uses catalog float bounds and the owned inputs to construct a mathematical plan.
pub fn plan_reverse_unpriced(
    catalog: &Catalog,
    request: &PlanRequest,
) -> Result<PlanResponse, PlannerError> {
    plan_reverse_with_pricing(catalog, request, false)
}

fn plan_reverse_with_pricing(
    catalog: &Catalog,
    request: &PlanRequest,
    use_listings: bool,
) -> Result<PlanResponse, PlannerError> {
    let target = catalog.skin(&request.target_skin_id).ok_or_else(|| {
        PlannerError::Validation(format!(
            "unknown target_skin_id: {}",
            request.target_skin_id
        ))
    })?;
    if request.stattrak && !target.stattrak_supported {
        return Err(PlannerError::Validation(format!(
            "{} has no StatTrak variant in the catalog",
            target.name
        )));
    }
    if target.rarity != Rarity::Covert {
        return Err(PlannerError::Validation(
            "this MVP reverse planner currently materializes normal 10-item paths to Covert targets".to_owned(),
        ));
    }
    let (acceptable_low, acceptable_high, target_center) =
        request
            .target
            .requested_bounds(request.delta, target.min_float, target.max_float)?;
    let target_adjusted = adjusted_float(target_center, target)?;
    let candidate_input_skins = catalog.input_skins_for_variant(target, request.stattrak);
    if candidate_input_skins.is_empty() {
        return Err(PlannerError::Validation(format!(
            "no {:?} inputs are known for {}",
            target.rarity.previous(),
            target.name
        )));
    }
    let owned = resolve_inputs(catalog, &request.owned_inputs, request.stattrak)?;
    let valid_input_ids: Vec<String> = candidate_input_skins
        .iter()
        .map(|skin| skin.id.clone())
        .collect();
    if owned
        .iter()
        .any(|input| !valid_input_ids.iter().any(|id| id == &input.skin.id))
    {
        return Err(PlannerError::Validation(format!(
            "owned items must be {:?} from {}",
            target.rarity.previous(),
            target.collection_name
        )));
    }
    if owned.len() > 10 {
        return Err(PlannerError::Validation(
            "a standard contract cannot contain more than 10 owned inputs".to_owned(),
        ));
    }
    let required = 10 - owned.len();
    // The limit is per input skin: a marketplace provider may deliberately
    // collect a broad pool for every valid trade-up path.  Applying this as a
    // global cap would silently discard all but the cheapest skin's candidates.
    let raw_listings = if use_listings && required > 0 {
        let listing_limit = request.listing_limit.unwrap_or(200).clamp(1, 200);
        catalog.fixture_listings_for_skins(&valid_input_ids, listing_limit)
    } else {
        Vec::new()
    };
    let mut seen_listing_ids = HashSet::new();
    let candidates = raw_listings
        .iter()
        .filter_map(|listing| {
            let skin = catalog.skin(&listing.skin_id)?;
            let adjusted = adjusted_float(listing.float_value, skin).ok()?;
            seen_listing_ids
                .insert(listing.id.as_str())
                .then_some(Candidate {
                    listing,
                    skin,
                    adjusted,
                })
        })
        .collect::<Vec<_>>();
    if required == 0 || candidates.len() < required {
        return ideal_reverse_plan(
            catalog,
            request,
            target,
            &candidate_input_skins,
            &owned,
            target_adjusted,
            acceptable_low,
            acceptable_high,
            target_center,
        );
    }
    let (best, optimizer) = if candidates.len() <= 28 {
        let mut selected = Vec::with_capacity(required);
        let mut best = None;
        search_combinations(
            &candidates,
            &owned,
            required,
            target,
            acceptable_low,
            acceptable_high,
            target_center,
            &request.priority,
            0,
            &mut selected,
            &mut best,
        );
        (
            best,
            "exact combination enumeration over the available listing pool".to_owned(),
        )
    } else {
        (
            search_combinations_beam(
                &candidates,
                &owned,
                required,
                target,
                target_adjusted,
                acceptable_low,
                acceptable_high,
                target_center,
                &request.priority,
            ),
            format!(
                "bounded beam search over {} listings (beam width {})",
                candidates.len(),
                BEAM_WIDTH
            ),
        )
    };
    let Some(best) = best else {
        return Err(PlannerError::Validation(
            "no candidate combination could be selected".to_owned(),
        ));
    };

    let mut resolved_request = request
        .owned_inputs
        .iter()
        .map(|input| InputRequest {
            skin_id: input.skin_id.clone(),
            float_value: input.float_value,
            inspect_link: input.inspect_link.clone(),
        })
        .collect::<Vec<_>>();
    for candidate in &best.candidates {
        resolved_request.push(InputRequest {
            skin_id: candidate.skin.id.clone(),
            float_value: candidate.listing.float_value,
            inspect_link: None,
        });
    }
    let analysis = analyze_contract(
        catalog,
        AnalyzeRequest {
            contract_size: 10,
            stattrak: request.stattrak,
            inputs: resolved_request,
        },
    )?;
    let target_outcome = analysis
        .outcomes
        .iter()
        .find(|outcome| outcome.skin_id == target.id)
        .ok_or_else(|| {
            PlannerError::Catalog("target missing from its own contract outcomes".to_owned())
        })?;
    let target_probability = target_outcome.probability_percent.clone();
    let status = if best.within_target {
        match request.target {
            TargetConstraint::Exact { value } if best.predicted.to_bits() == value.to_bits() => {
                "exact"
            }
            _ => "within_tolerance",
        }
    } else {
        "closest"
    };
    let uses_steam_market = best
        .candidates
        .iter()
        .all(|candidate| candidate.listing.source == "steam_community_market");
    let message = match status {
        "exact" => "Найден bit-exact float32 результат для выбранной цели.".to_owned(),
        "within_tolerance" => {
            if uses_steam_market {
                "Найден набор активных лотов Steam Community Market в допустимом диапазоне."
                    .to_owned()
            } else {
                "Найден самый дешёвый набор доступных лотов в допустимом диапазоне.".to_owned()
            }
        }
        _ => "Набора в допустимом диапазоне нет; показан ближайший из доступных лотов.".to_owned(),
    };

    let owned_listings = owned
        .iter()
        .enumerate()
        .map(|(index, input)| PlannedListing {
            slot: index + 1,
            listing_id: None,
            source: "owned".to_owned(),
            skin_id: input.skin.id.clone(),
            skin_name: input.skin.name.clone(),
            float_value: Float32Value::new(input.float_value),
            adjusted_float: Float32Value::new(
                adjusted_float(input.float_value, input.skin).expect("validated"),
            ),
            price_cents: None,
            market_url: None,
            inspect_link: None,
            owned: true,
        });
    let fixture_listings = best
        .candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| PlannedListing {
            slot: owned.len() + index + 1,
            listing_id: Some(candidate.listing.id.clone()),
            source: candidate.listing.source.clone(),
            skin_id: candidate.skin.id.clone(),
            skin_name: candidate.skin.name.clone(),
            float_value: Float32Value::new(candidate.listing.float_value),
            adjusted_float: Float32Value::new(candidate.adjusted),
            price_cents: Some(candidate.listing.price_cents),
            market_url: Some(candidate.listing.market_url.clone()),
            inspect_link: candidate.listing.inspect_link.clone(),
            owned: false,
        });

    Ok(PlanResponse {
        status: status.to_owned(),
        message,
        target_skin: target.clone(),
        target_adjusted: Float32Value::new(target_adjusted),
        acceptable_output_range: [
            Float32Value::new(acceptable_low),
            Float32Value::new(acceptable_high),
        ],
        contract_size: 10,
        target_probability,
        candidate_input_skins: candidate_input_skins.into_iter().cloned().collect(),
        selected_inputs: owned_listings.chain(fixture_listings).collect(),
        total_price_cents: best.total_price_cents,
        pricing_available: true,
        predicted_target_float: Float32Value::new(best.predicted),
        target_distance: Float32Value::new(best.distance),
        target_wear: target_outcome.wear.clone(),
        all_outcomes: analysis.outcomes,
        optimizer,
        warnings: [
            if uses_steam_market {
                "Steam Community Market listing содержит цену покупателя с комиссией, ссылку на Market, inspect link и exact raw float на момент чтения HTML; перед покупкой проверьте актуальный статус лота."
                    .to_owned()
            } else {
                "fixture означает, что это детерминированный тестовый лот, а не проверяемое объявление Steam Market.".to_owned()
            },
            "delta применяется как допустимое отклонение результата от цели; формула и все промежуточные операции — float32.".to_owned(),
        ]
        .into(),
    })
}

// The raw float is rounded before it is normalized again. With a fixed
// prefix, the forward result is monotonic in the last slot's raw float.
fn refine_last_float(
    seed: f32,
    input_skin: &Skin,
    prefix_sum: f32,
    target: &Skin,
    objective: f32,
    acceptable: std::ops::RangeInclusive<f32>,
) -> Result<f32, PlannerError> {
    let predict = |raw| -> Result<f32, PlannerError> {
        let sum = f32_add(prefix_sum, adjusted_float(raw, input_skin)?);
        Ok(output_float(f32_div(sum, 10.0), target))
    };
    let initial = predict(seed)?;
    if initial == objective {
        return Ok(seed);
    }
    let (mut low, mut high) = if initial < objective {
        (seed, input_skin.max_float)
    } else {
        (input_skin.min_float, seed)
    };
    loop {
        let mid = low.midpoint(high);
        if mid == low || mid == high {
            break;
        }
        let predicted = predict(mid)?;
        if predicted == objective {
            return Ok(mid);
        } else if predicted < objective {
            low = mid;
        } else {
            high = mid;
        }
    }
    let rank = |predicted: f32| {
        (
            !acceptable.contains(&predicted),
            (predicted - objective).abs(),
        )
    };
    let mut best = seed;
    let mut best_rank = rank(initial);
    for raw in [low, high] {
        let candidate_rank = rank(predict(raw)?);
        if candidate_rank < best_rank {
            best = raw;
            best_rank = candidate_rank;
        }
    }
    Ok(best)
}

#[allow(clippy::too_many_arguments)]
fn ideal_reverse_plan(
    catalog: &Catalog,
    request: &PlanRequest,
    target: &Skin,
    candidate_input_skins: &[&Skin],
    owned: &[ResolvedInput<'_>],
    target_adjusted: f32,
    acceptable_low: f32,
    acceptable_high: f32,
    target_center: f32,
) -> Result<PlanResponse, PlannerError> {
    let required = 10 - owned.len();
    let mut resolved_inputs = request.owned_inputs.clone();
    let mut generated_listings = Vec::with_capacity(required);
    if required > 0 {
        let input_skin = candidate_input_skins[0];
        let owned_sum = owned.iter().fold(0.0_f32, |sum, input| {
            f32_add(
                sum,
                adjusted_float(input.float_value, input.skin).expect("validated owned item"),
            )
        });
        let ideal_adjusted = f32_div(
            f32_sub(f32_mul(target_adjusted, 10.0), owned_sum),
            required as f32,
        );
        let ideal_float = output_float(ideal_adjusted.clamp(0.0, 1.0), input_skin)
            .clamp(input_skin.min_float, input_skin.max_float);
        let mut prefix_sum = owned_sum;
        for index in 0..required {
            let raw = if index + 1 == required {
                refine_last_float(
                    ideal_float,
                    input_skin,
                    prefix_sum,
                    target,
                    target_center,
                    acceptable_low..=acceptable_high,
                )?
            } else {
                ideal_float
            };
            let adjusted = adjusted_float(raw, input_skin)?;
            prefix_sum = f32_add(prefix_sum, adjusted);
            resolved_inputs.push(InputRequest {
                skin_id: input_skin.id.clone(),
                float_value: raw,
                inspect_link: None,
            });
            generated_listings.push(PlannedListing {
                slot: owned.len() + index + 1,
                listing_id: None,
                source: "ideal_math".to_owned(),
                skin_id: input_skin.id.clone(),
                skin_name: input_skin.name.clone(),
                float_value: Float32Value::new(raw),
                adjusted_float: Float32Value::new(adjusted),
                price_cents: None,
                market_url: None,
                inspect_link: None,
                owned: false,
            });
        }
    }
    let analysis = analyze_contract(
        catalog,
        AnalyzeRequest {
            contract_size: 10,
            stattrak: request.stattrak,
            inputs: resolved_inputs,
        },
    )?;
    let target_outcome = analysis
        .outcomes
        .iter()
        .find(|outcome| outcome.skin_id == target.id)
        .ok_or_else(|| {
            PlannerError::Catalog("target missing from its own contract outcomes".to_owned())
        })?;
    let predicted = target_outcome.predicted_float.value;
    let within_target = predicted >= acceptable_low && predicted <= acceptable_high;
    let status = if within_target {
        match request.target {
            TargetConstraint::Exact { value } if predicted.to_bits() == value.to_bits() => "exact",
            _ => "within_tolerance",
        }
    } else {
        "closest"
    };
    let owned_listings = owned
        .iter()
        .enumerate()
        .map(|(index, input)| PlannedListing {
            slot: index + 1,
            listing_id: None,
            source: "owned".to_owned(),
            skin_id: input.skin.id.clone(),
            skin_name: input.skin.name.clone(),
            float_value: Float32Value::new(input.float_value),
            adjusted_float: Float32Value::new(
                adjusted_float(input.float_value, input.skin).expect("validated"),
            ),
            price_cents: None,
            market_url: None,
            inspect_link: None,
            owned: true,
        });
    Ok(PlanResponse {
        status: status.to_owned(),
        message: if required == 0 {
            "Рассчитан контракт из ваших предметов."
        } else if within_target {
            "Построен математический контракт."
        } else {
            "Показан ближайший математический контракт."
        }.to_owned(),
        target_skin: target.clone(),
        target_adjusted: Float32Value::new(target_adjusted),
        acceptable_output_range: [
            Float32Value::new(acceptable_low),
            Float32Value::new(acceptable_high),
        ],
        contract_size: 10,
        target_probability: target_outcome.probability_percent.clone(),
        candidate_input_skins: candidate_input_skins.iter().map(|skin| (*skin).clone()).collect(),
        selected_inputs: owned_listings.chain(generated_listings).collect(),
        total_price_cents: 0,
        pricing_available: false,
        predicted_target_float: Float32Value::new(predicted),
        target_distance: Float32Value::new(f32_abs(f32_sub(predicted, target_center))),
        target_wear: target_outcome.wear.clone(),
        all_outcomes: analysis.outcomes,
        optimizer: "analytical float32 calculation".to_owned(),
        warnings: vec![
            "delta применяется к результату; все промежуточные операции выполняются как последовательные float32.".to_owned(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    #[test]
    fn normalizes_knight_and_calculates_dragon_lore_with_float32() {
        let catalog = Catalog::load_embedded().unwrap();
        let knight = catalog.skin("m4a1s-knight").unwrap();
        let dragon_lore = catalog.skin("awp-dragon-lore").unwrap();
        let adjusted = adjusted_float(0.01_f32, knight).unwrap();
        let average = average_adjusted(std::iter::repeat_n(adjusted, 10), 10);
        let output = output_float(average, dragon_lore);

        // 0.01f32 / 0.1f32 is one ULP below the decimal-looking 0.1f32.
        assert_eq!(adjusted.to_bits(), 0x3dcc_cccc);
        assert_eq!(output.to_bits(), 0.07_f32.to_bits());
        assert_eq!(wear_info(output).name, "Minimal Wear");
        assert!(wear_info(output).near_boundary);
    }

    #[test]
    fn partial_preview_exposes_possible_outcomes_and_an_honest_float_range() {
        let catalog = Catalog::load_embedded().unwrap();
        let preview = preview_partial_contract(
            &catalog,
            PartialAnalyzeRequest {
                stattrak: false,
                inputs: vec![Some(PartialInputRequest {
                    skin_id: "m4a1s-knight".to_owned(),
                    float_value: None,
                })],
            },
        )
        .unwrap();

        assert_eq!(preview.selected_slots, 1);
        assert_eq!(preview.floats_specified, 0);
        assert_eq!(preview.remaining_float_slots, 10);
        let dragon_lore = preview
            .outcomes
            .iter()
            .find(|outcome| outcome.skin_id == "awp-dragon-lore")
            .unwrap();
        assert_eq!(dragon_lore.predicted_float_min.value, 0.0);
        assert_eq!(dragon_lore.predicted_float_max.value, 0.7);
        assert_eq!(dragon_lore.probability_min, 0.1);
        assert_eq!(dragon_lore.probability_max, 1.0);
    }

    #[test]
    fn partial_preview_tightens_odds_as_skins_are_selected_without_floats() {
        let catalog = Catalog::load_embedded().unwrap();
        let knight = Some(PartialInputRequest {
            skin_id: "m4a1s-knight".into(),
            float_value: Some(0.001),
        });
        let cartel = Some(PartialInputRequest {
            skin_id: "ak47-cartel".into(),
            float_value: None,
        });
        let mut request = PartialAnalyzeRequest {
            stattrak: false,
            inputs: std::iter::repeat_n(knight, 6)
                .chain(std::iter::repeat_n(cartel.clone(), 3))
                .collect(),
        };

        let preview = preview_partial_contract(&catalog, request.clone()).unwrap();
        assert_eq!(preview.selected_slots, 9);
        assert_eq!(preview.floats_specified, 6);
        assert_eq!(preview.remaining_float_slots, 4);
        assert_eq!(preview.outcomes.len(), 3);
        for outcome in &preview.outcomes {
            let expected = match outcome.skin_id.as_str() {
                "awp-dragon-lore" => (6, 0.60, 0.70),
                "awp-mano-war" | "galil-chatterbox" => (3, 0.15, 0.20),
                id => panic!("unexpected outcome {id}"),
            };
            assert_eq!(
                (
                    outcome.known_inputs_from_collection,
                    outcome.probability_min,
                    outcome.probability_max,
                ),
                expected
            );
        }

        request.inputs.push(cartel);
        let filled = preview_partial_contract(&catalog, request).unwrap();
        assert_eq!(filled.selected_slots, 10);
        assert_eq!(filled.floats_specified, 6);
        assert_eq!(filled.remaining_float_slots, 4);
        for (outcome, previous) in filled.outcomes.iter().zip(preview.outcomes) {
            let expected = if outcome.skin_id == "awp-dragon-lore" {
                0.60
            } else {
                0.20
            };
            assert_eq!(outcome.probability_min, expected);
            assert_eq!(outcome.probability_max, expected);
            assert_eq!(
                outcome.predicted_float_min.bits,
                previous.predicted_float_min.bits
            );
            assert_eq!(
                outcome.predicted_float_max.bits,
                previous.predicted_float_max.bits
            );
        }
    }

    #[test]
    fn complete_preview_matches_exact_outcome_bits() {
        let embedded = Catalog::load_embedded().unwrap();
        let mut fixture: serde_json::Value =
            serde_json::from_str(&embedded.to_persisted_json().unwrap()).unwrap();
        let mut third_chroma_outcome = embedded.skin("galil-chatterbox").unwrap().clone();
        third_chroma_outcome.id = "third-chroma-outcome".into();
        fixture["skins"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::to_value(third_chroma_outcome).unwrap());
        let catalog = Catalog::from_persisted_json(&fixture.to_string()).unwrap();
        let inputs: Vec<_> = (0..10)
            .map(|slot| InputRequest {
                skin_id: if slot == 5 {
                    "m4a1s-knight"
                } else {
                    "ak47-cartel"
                }
                .into(),
                float_value: 0.001 * (slot + 1) as f32,
                inspect_link: None,
            })
            .collect();
        let preview = preview_partial_contract(
            &catalog,
            PartialAnalyzeRequest {
                stattrak: false,
                inputs: inputs
                    .iter()
                    .map(|input| {
                        Some(PartialInputRequest {
                            skin_id: input.skin_id.clone(),
                            float_value: Some(input.float_value),
                        })
                    })
                    .collect(),
            },
        )
        .unwrap();
        let exact = analyze_contract(
            &catalog,
            AnalyzeRequest {
                contract_size: 10,
                stattrak: false,
                inputs,
            },
        )
        .unwrap();

        assert_eq!(preview.floats_specified, 10);
        assert_eq!(preview.remaining_float_slots, 0);
        assert_eq!(exact.outcomes.len(), 4);
        assert_eq!(preview.outcomes.len(), exact.outcomes.len());
        for (partial, exact) in preview.outcomes.iter().zip(exact.outcomes) {
            assert_eq!(partial.skin_id, exact.skin_id);
            if exact.skin_id != "awp-dragon-lore" {
                // Dividing the collection's 9/10 share by 3 rounds one ULP below 9/30.
                assert_eq!(exact.probability.to_bits(), 0x3e99_9999);
            }
            assert_eq!(
                partial.probability_min.to_bits(),
                exact.probability.to_bits()
            );
            assert_eq!(
                partial.probability_max.to_bits(),
                exact.probability.to_bits()
            );
            assert_eq!(partial.predicted_float_min.bits, exact.predicted_float.bits);
            assert_eq!(partial.predicted_float_max.bits, exact.predicted_float.bits);
        }
    }

    #[test]
    fn sparse_preview_maximum_matches_exact_slot_order() {
        let catalog = Catalog::load_embedded().unwrap();
        let knight = "m4a1s-knight";
        let preview = preview_partial_contract(
            &catalog,
            PartialAnalyzeRequest {
                stattrak: false,
                inputs: std::iter::repeat_n(None, 7)
                    .chain(std::iter::repeat_n(
                        Some(PartialInputRequest {
                            skin_id: knight.into(),
                            float_value: Some(0.001),
                        }),
                        3,
                    ))
                    .collect(),
            },
        )
        .unwrap();
        assert_eq!(preview.selected_slots, 3);
        assert_eq!(preview.floats_specified, 3);
        assert_eq!(preview.remaining_float_slots, 7);
        assert_eq!(preview.outcomes[0].skin_id, "awp-dragon-lore");
        assert_eq!(preview.outcomes[0].predicted_float_max.bits, 0x3efb_f489);

        let exact = analyze_contract(
            &catalog,
            AnalyzeRequest {
                contract_size: 10,
                stattrak: false,
                inputs: (0..10)
                    .map(|slot| InputRequest {
                        skin_id: knight.into(),
                        float_value: if slot < 7 { 0.1 } else { 0.001 },
                        inspect_link: None,
                    })
                    .collect(),
            },
        )
        .unwrap();
        assert_eq!(
            preview.outcomes[0].predicted_float_max.bits,
            exact.outcomes[0].predicted_float.bits
        );
    }

    #[test]
    fn partial_preview_accepts_compact_and_nullable_json_slots() {
        let catalog = Catalog::load_embedded().unwrap();
        let preview = |json| {
            let request = serde_json::from_str(json).unwrap();
            let response = preview_partial_contract(&catalog, request).unwrap();
            serde_json::to_value(response).unwrap()
        };

        let compact = preview(r#"{"inputs":[{"skin_id":"m4a1s-knight","float_value":0.001}]}"#);
        let padded = preview(
            r#"{"inputs":[{"skin_id":"m4a1s-knight","float_value":0.001},null,null,null,null,null,null,null,null,null]}"#,
        );
        assert_eq!(compact, padded);

        let sparse: PartialAnalyzeRequest = serde_json::from_str(
            r#"{"inputs":[null,{"skin_id":"m4a1s-knight","float_value":0.001},null,{"skin_id":"ak47-cartel"}]}"#,
        )
        .unwrap();
        assert!(sparse.inputs[0].is_none());
        assert_eq!(sparse.inputs[1].as_ref().unwrap().float_value, Some(0.001));
        assert!(sparse.inputs[2].is_none());
        assert!(sparse.inputs[3].as_ref().unwrap().float_value.is_none());

        assert!(serde_json::from_str::<PartialAnalyzeRequest>(r#"{"inputs":[17]}"#).is_err());
    }

    #[test]
    fn partial_preview_rejects_invalid_requests() {
        let catalog = Catalog::load_embedded().unwrap();
        for (json, expected) in [
            (r#"{"inputs":[]}"#, "at least one"),
            (r#"{"inputs":[null,null]}"#, "at least one"),
            (
                r#"{"inputs":[{"skin_id":"m4a1s-knight"},null,null,null,null,null,null,null,null,null,null]}"#,
                "at most 10",
            ),
            (r#"{"inputs":[{"skin_id":"missing"}]}"#, "unknown skin_id"),
            (
                r#"{"inputs":[null,{"skin_id":"m4a1s-knight","float_value":0.2}]}"#,
                "outside",
            ),
            (
                r#"{"inputs":[{"skin_id":"m4a1s-knight"},null,{"skin_id":"awp-dragon-lore"}]}"#,
                "same rarity",
            ),
            (
                r#"{"stattrak":true,"inputs":[{"skin_id":"m4a1s-knight"}]}"#,
                "has no StatTrak",
            ),
            (
                r#"{"inputs":[{"skin_id":"awp-dragon-lore"}]}"#,
                "no standard 10-item trade-up tier",
            ),
        ] {
            let request = serde_json::from_str(json).unwrap();
            let error = preview_partial_contract(&catalog, request).unwrap_err();
            assert!(
                matches!(error, PlannerError::Validation(message) if message.contains(expected))
            );
        }
    }

    #[test]
    fn stattrak_excludes_normal_only_outcomes_from_preview_and_exact_odds() {
        let embedded = Catalog::load_embedded().unwrap();
        let mut data: serde_json::Value =
            serde_json::from_str(&embedded.to_persisted_json().unwrap()).unwrap();
        for skin in data["skins"].as_array_mut().unwrap() {
            // One other collection has a StatTrak input, but no StatTrak output.
            // Chroma has two outputs, only one of which supports this variant here.
            skin["stattrak_supported"] = serde_json::json!(matches!(
                skin["id"].as_str().unwrap(),
                "m4a1s-knight" | "ak47-cartel" | "galil-chatterbox"
            ));
        }
        let catalog = Catalog::from_persisted_json(&data.to_string()).unwrap();
        let input = PartialInputRequest {
            skin_id: "ak47-cartel".into(),
            float_value: None,
        };
        let preview = preview_partial_contract(
            &catalog,
            PartialAnalyzeRequest {
                stattrak: true,
                inputs: vec![Some(input)],
            },
        )
        .unwrap();
        assert_eq!(preview.outcomes.len(), 1);
        let outcome = &preview.outcomes[0];
        assert_eq!(outcome.skin_id, "galil-chatterbox");
        assert_eq!(
            (outcome.probability_min, outcome.probability_max),
            (1.0, 1.0)
        );
        let exact = analyze_contract(
            &catalog,
            AnalyzeRequest {
                contract_size: 10,
                stattrak: true,
                inputs: vec![
                    InputRequest {
                        skin_id: "ak47-cartel".into(),
                        float_value: 0.14,
                        inspect_link: None
                    };
                    10
                ],
            },
        )
        .unwrap();
        assert_eq!(exact.outcomes.len(), 1);
        assert_eq!(exact.outcomes[0].probability, 1.0);
    }

    #[test]
    fn partial_preview_has_exact_odds_when_only_one_collection_is_eligible() {
        let catalog = Catalog::load_embedded().unwrap();
        let preview = preview_partial_contract(
            &catalog,
            PartialAnalyzeRequest {
                stattrak: true,
                inputs: vec![Some(PartialInputRequest {
                    skin_id: "ak47-cartel".into(),
                    float_value: None,
                })],
            },
        )
        .unwrap();
        assert_eq!(preview.selected_slots, 1);
        assert_eq!(preview.outcomes.len(), 2);
        for outcome in preview.outcomes {
            assert_eq!(outcome.known_inputs_from_collection, 1);
            assert_eq!(outcome.probability_min, 0.5);
            assert_eq!(outcome.probability_max, 0.5);
        }
    }

    #[test]
    fn floatjitsu_regression_uses_sequential_f32_sum() {
        let cap_skin = Skin {
            id: "fixture".into(),
            name: "fixture".into(),
            collection_id: "fixture".into(),
            collection_name: "fixture".into(),
            rarity: Rarity::Classified,
            min_float: 0.0,
            max_float: 0.8,
            stattrak_supported: false,
            def_index: None,
            paint_index: None,
        };
        let out_skin = Skin {
            max_float: 0.8,
            min_float: 0.06,
            ..cap_skin.clone()
        };
        let raw = f32::from_bits(0x3d62_d947);
        let adjusted = adjusted_float(raw, &cap_skin).unwrap();
        let average = average_adjusted(std::iter::repeat_n(adjusted, 10), 10);
        let output = output_float(average, &out_skin);

        assert_eq!(adjusted.to_bits(), 0x3d8d_c7cc);
        assert_eq!(average.to_bits(), 0x3d8d_c7cd);
        assert_eq!(output.to_bits(), 0x3de3_cc2c);
    }

    #[test]
    fn calculates_one_hundred_percent_dragon_lore_path() {
        let catalog = Catalog::load_embedded().unwrap();
        let response = analyze_contract(
            &catalog,
            AnalyzeRequest {
                contract_size: 10,
                stattrak: false,
                inputs: (0..10)
                    .map(|_| InputRequest {
                        skin_id: "m4a1s-knight".into(),
                        float_value: 0.01,
                        inspect_link: None,
                    })
                    .collect(),
            },
        )
        .unwrap();

        assert_eq!(response.outcomes.len(), 1);
        assert_eq!(response.outcomes[0].skin_id, "awp-dragon-lore");
        assert_eq!(response.outcomes[0].probability, 1.0);
    }

    #[test]
    fn rejects_mixed_rarity() {
        let catalog = Catalog::load_embedded().unwrap();
        let error = analyze_contract(
            &catalog,
            AnalyzeRequest {
                contract_size: 10,
                stattrak: false,
                inputs: (0..10)
                    .map(|slot| InputRequest {
                        skin_id: if slot == 0 {
                            "awp-dragon-lore"
                        } else {
                            "m4a1s-knight"
                        }
                        .into(),
                        float_value: 0.01,
                        inspect_link: None,
                    })
                    .collect(),
            },
        )
        .unwrap_err();

        assert!(error.to_string().contains("outside") || error.to_string().contains("same rarity"));
    }

    #[test]
    fn reverse_plan_keeps_owned_slots_and_fills_the_rest() {
        let catalog = Catalog::load_embedded().unwrap();
        let plan = plan_reverse(
            &catalog,
            PlanRequest {
                target_skin_id: "awp-dragon-lore".into(),
                target: TargetConstraint::Exact { value: 0.15 },
                delta: 0.0001,
                stattrak: false,
                owned_inputs: (0..5)
                    .map(|_| InputRequest {
                        skin_id: "m4a1s-knight".into(),
                        float_value: 0.021_428_57,
                        inspect_link: None,
                    })
                    .collect(),
                priority: PlanningPriority::Cheapest,
                listing_limit: None,
            },
        )
        .unwrap();

        assert_eq!(plan.selected_inputs.len(), 10);
        assert_eq!(
            plan.selected_inputs
                .iter()
                .filter(|input| input.owned)
                .count(),
            5
        );
        assert_eq!(plan.status, "within_tolerance");
        assert_eq!(plan.target_probability, "100.00%");
        assert!(plan.pricing_available);
        assert!(plan.total_price_cents > 0);
        assert!(
            plan.selected_inputs[5..]
                .iter()
                .all(|input| input.source == "fixture")
        );
    }

    #[test]
    fn unpriced_maximum_keeps_the_in_range_side_of_a_rounding_gap() {
        let snapshot = br#"[
          {"id":"fennec","name":"Fennec Fox","min_float":0.0,"max_float":0.8,"rarity":{"id":"rarity_legendary_weapon"},"stattrak":false,"collections":[{"id":"mirage","name":"Mirage"}]},
          {"id":"hydra","name":"Desert Hydra","min_float":0.0,"max_float":0.6,"rarity":{"id":"rarity_ancient_weapon"},"stattrak":false,"collections":[{"id":"mirage","name":"Mirage"}]}
        ]"#;
        let catalog = Catalog::from_upstream_snapshot(snapshot, "test", "now".into()).unwrap();
        let request: PlanRequest = serde_json::from_value(serde_json::json!({
            "target_skin_id": "mirage/hydra", "target": { "mode": "maximum", "value": 0.00194 },
            "delta": 0.0
        }))
        .unwrap();
        let plan = plan_reverse_unpriced(&catalog, &request).unwrap();
        assert_eq!(plan.status, "within_tolerance");
        assert!(plan.predicted_target_float.value <= 0.00194_f32);
    }

    #[test]
    fn unpriced_stattrak_plan_hits_reachable_exact_float_after_rounding() {
        let catalog = Catalog::load_embedded().unwrap();
        let request: PlanRequest = serde_json::from_value(serde_json::json!({
            "target_skin_id": "awp-mano-war", "target": { "mode": "exact", "value": 0.17 },
            "stattrak": true, "delta": 0.0
        }))
        .unwrap();
        let plan = plan_reverse_unpriced(&catalog, &request).unwrap();
        assert_eq!(plan.status, "exact");
        assert_eq!(plan.predicted_target_float.bits, 0.17_f32.to_bits());
        let inputs = plan
            .selected_inputs
            .iter()
            .map(|slot| InputRequest {
                skin_id: slot.skin_id.clone(),
                float_value: slot.float_value.value,
                inspect_link: None,
            })
            .collect();
        let checked = analyze_contract(
            &catalog,
            AnalyzeRequest {
                contract_size: 10,
                stattrak: true,
                inputs,
            },
        )
        .unwrap();
        let target = checked
            .outcomes
            .iter()
            .find(|row| row.skin_id == request.target_skin_id)
            .unwrap();
        assert_eq!(
            target.predicted_float.bits,
            plan.predicted_target_float.bits
        );
    }

    #[test]
    fn full_catalog_without_listings_returns_an_ideal_math_contract() {
        let snapshot = br#"[
          {"id":"classified","name":"Input","min_float":0.09,"max_float":0.66,"rarity":{"id":"rarity_legendary_weapon"},"stattrak":true,"collections":[{"id":"collection-test","name":"Test"}]},
          {"id":"covert","name":"Target","min_float":0.06,"max_float":0.8,"rarity":{"id":"rarity_ancient_weapon"},"stattrak":true,"collections":[{"id":"collection-test","name":"Test"}]}
        ]"#;
        let catalog = Catalog::from_upstream_snapshot(snapshot, "test", "now".to_owned()).unwrap();
        let plan = plan_reverse(
            &catalog,
            PlanRequest {
                target_skin_id: "collection-test/covert".into(),
                target: TargetConstraint::Exact { value: 0.8 },
                delta: 0.0001,
                stattrak: false,
                owned_inputs: Vec::new(),
                priority: PlanningPriority::Cheapest,
                listing_limit: None,
            },
        )
        .unwrap();

        assert!(
            plan.selected_inputs
                .iter()
                .all(|input| input.source == "ideal_math" && input.float_value.value == 0.66)
        );
        assert!(!plan.pricing_available);
        assert_eq!(plan.status, "exact");
    }

    #[test]
    fn large_listing_pool_uses_combination_search_without_reusing_listings() {
        let catalog = Catalog::load_embedded().unwrap();
        let listings = (0..200)
            .map(|index| FixtureListing {
                id: format!("live-{index}"),
                skin_id: "m4a1s-knight".to_owned(),
                float_value: 0.021_25 + index as f32 * 0.000_01,
                price_cents: 10_000 + index,
                market_url: format!("https://example.test/item/{index}"),
                source: "steam_community_market".to_owned(),
                inspect_link: Some(format!("steam://inspect/{index}")),
            })
            .collect();
        let catalog = catalog.with_listings(listings);
        let plan = plan_reverse(
            &catalog,
            PlanRequest {
                target_skin_id: "awp-dragon-lore".to_owned(),
                target: TargetConstraint::Exact { value: 0.15 },
                delta: 0.0001,
                stattrak: false,
                owned_inputs: Vec::new(),
                priority: PlanningPriority::Cheapest,
                listing_limit: Some(200),
            },
        )
        .unwrap();
        let listing_ids = plan
            .selected_inputs
            .iter()
            .filter_map(|input| input.listing_id.as_ref())
            .collect::<std::collections::HashSet<_>>();

        assert!(plan.optimizer.starts_with("bounded beam search"));
        assert_eq!(plan.selected_inputs.len(), 10);
        assert_eq!(listing_ids.len(), 10);
        assert!(plan.pricing_available);
    }
}
