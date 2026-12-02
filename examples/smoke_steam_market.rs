use std::{collections::HashSet, env, process::ExitCode, time::Duration};

use cs_float_planner::{
    catalog::Catalog,
    domain::{FixtureListing, PlanRequest, PlanningPriority, Skin, TargetConstraint, plan_reverse},
    market::MarketProvider,
};
use reqwest::Url;

const INPUT_ID: &str = "ak47-cartel";
const TARGET_ID: &str = "awp-mano-war";
const MARKET_BASE: &str = "https://steamcommunity.com/market/listings/730/";
const NETWORK_DEADLINE_SECS: u64 = 30;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let stattrak = match (args.next(), args.next()) {
        (None, None) => false,
        (Some(flag), None) if flag == "--stattrak" => true,
        _ => {
            eprintln!("Usage: smoke-steam-market.sh [--stattrak]");
            return ExitCode::from(2);
        }
    };
    match smoke(stattrak).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Steam Market smoke failed: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn smoke(stattrak: bool) -> Result<(), String> {
    if env::var_os("STEAM_MARKET_BASE_URL").is_some_and(|base| base != MARKET_BASE) {
        return Err("the smoke probe requires the public Steam Community Market endpoint".into());
    }

    let embedded = Catalog::load_embedded().map_err(|error| error.to_string())?;
    let target = embedded
        .skin(TARGET_ID)
        .ok_or_else(|| format!("embedded catalog is missing target {TARGET_ID}"))?;
    let input = embedded
        .input_skins_for_target(target)
        .into_iter()
        .find(|skin| skin.id == INPUT_ID)
        .ok_or_else(|| format!("embedded catalog is missing {INPUT_ID} → {TARGET_ID}"))?;
    if stattrak && !(input.stattrak_supported && target.stattrak_supported) {
        return Err("the selected catalog path does not support StatTrak".into());
    }

    // Use only the two real skin records. The Cartel's five exteriors limit
    // the production provider to ten listing pages without using fixture lots.
    let catalog = Catalog::from_persisted_json(
        &serde_json::json!({
            "schema_version": embedded.schema_version,
            "source": embedded.source,
            "skins": [input, target],
        })
        .to_string(),
    )?;
    let request = PlanRequest {
        target_skin_id: target.id.clone(),
        target: TargetConstraint::Maximum {
            value: target.max_float,
        },
        delta: 0.0,
        stattrak,
        owned_inputs: Vec::new(),
        priority: PlanningPriority::Cheapest,
        listing_limit: None,
    };
    let provider = MarketProvider::from_environment()?;
    let variant = if stattrak { "StatTrak" } else { "normal" };
    eprintln!(
        "Checking {variant} {} listings on Steam Market…",
        input.name
    );
    let listings = tokio::time::timeout(
        Duration::from_secs(NETWORK_DEADLINE_SECS),
        provider.listings_for_plan(&catalog, &request),
    )
    .await
    .map_err(|_| format!("provider exceeded the {NETWORK_DEADLINE_SECS}-second deadline"))?
    .map_err(|error| error.to_string())?
    .ok_or("disabled Steam Market provider")?;

    let usable_ids: HashSet<_> = listings
        .iter()
        .filter(|listing| actionable_inspect_link(listing, input, stattrak).is_some())
        .map(|listing| listing.id.clone())
        .collect();
    // The network probe focuses on one skin, but the contract still has the
    // full collection's outcome pool and goes through the ordinary optimizer.
    let plan = plan_reverse(&embedded.with_listings(listings), request)
        .map_err(|error| error.to_string())?;
    let selected_ids: HashSet<_> = plan
        .selected_inputs
        .iter()
        .filter_map(|slot| slot.listing_id.as_ref())
        .collect();
    if !plan.pricing_available
        || selected_ids.len() != 10
        || !selected_ids.iter().all(|id| usable_ids.contains(*id))
    {
        return Err(format!(
            "could not build ten distinct actionable {variant} listings for {} ({} usable candidates)",
            input.name,
            usable_ids.len()
        ));
    }
    println!(
        "Steam Market LIVE passed for {variant} {} → {}: 10 distinct listings, USD {}.{:02}, target float {}",
        input.name,
        target.name,
        plan.total_price_cents / 100,
        plan.total_price_cents % 100,
        plan.predicted_target_float.display,
    );
    Ok(())
}

fn actionable_inspect_link<'a>(
    listing: &'a FixtureListing,
    input: &Skin,
    stattrak: bool,
) -> Option<&'a str> {
    if listing.source != "steam_community_market"
        || listing.skin_id != input.id
        || !listing.id.parse::<u64>().is_ok_and(|id| id > 0)
        || !(input.min_float..=input.max_float).contains(&listing.float_value)
        || listing.price_cents == 0
    {
        return None;
    }
    let inspect_link = listing
        .inspect_link
        .as_deref()
        .filter(|link| is_inspect_link(link))?;

    let wear = match listing.float_value {
        value if value < 0.07 => "Factory New",
        value if value < 0.15 => "Minimal Wear",
        value if value < 0.38 => "Field-Tested",
        value if value < 0.45 => "Well-Worn",
        _ => "Battle-Scarred",
    };
    let prefix = if stattrak { "StatTrak™ " } else { "" };
    // The provider builds this URL only after matching Steam's actual
    // market_hash_name to the requested variant and exterior.
    let mut expected_url = Url::parse(MARKET_BASE).expect("valid Steam Market base");
    expected_url
        .path_segments_mut()
        .expect("Steam Market URL has a path")
        .pop_if_empty()
        .push(&format!("{prefix}{} ({wear})", input.name));
    expected_url
        .query_pairs_mut()
        .append_pair("buy", "1")
        .append_pair("listing", &listing.id);
    (listing.market_url == expected_url.as_str()).then_some(inspect_link)
}

fn is_inspect_link(link: &str) -> bool {
    link.strip_prefix("steam://run/730//")
        .or_else(|| link.strip_prefix("steam://rungame/730/76561202255233023/"))
        .and_then(|action| action.strip_prefix("+csgo_econ_action_preview%20"))
        .is_some_and(|payload| {
            !payload.is_empty() && payload.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_requires_a_priced_listing_of_the_requested_variant() {
        let catalog = Catalog::load_embedded().unwrap();
        let input = catalog.skin(INPUT_ID).unwrap();
        let mut listing = FixtureListing {
            id: "12345".into(),
            skin_id: INPUT_ID.into(),
            float_value: 0.25,
            price_cents: 1750,
            market_url: format!(
                "{MARKET_BASE}AK-47%20|%20Cartel%20(Field-Tested)?buy=1&listing=12345"
            ),
            source: "steam_community_market".into(),
            inspect_link: Some("steam://run/730//+csgo_econ_action_preview%20ABCDEF".into()),
        };
        assert!(actionable_inspect_link(&listing, input, false).is_some());
        assert!(actionable_inspect_link(&listing, input, true).is_none());

        listing.market_url = listing
            .market_url
            .replace("AK-47", "StatTrak%E2%84%A2%20AK-47");
        assert!(actionable_inspect_link(&listing, input, true).is_some());
        assert!(actionable_inspect_link(&listing, input, false).is_none());

        listing.price_cents = 0;
        assert!(actionable_inspect_link(&listing, input, true).is_none());
        listing.price_cents = 1750;
        listing.inspect_link =
            Some("steam://run/730//+csgo_econ_action_preview%20%propid:6%".into());
        assert!(actionable_inspect_link(&listing, input, true).is_none());
    }
}
