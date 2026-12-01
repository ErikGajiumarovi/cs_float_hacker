use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};

use reqwest::{Client, Url, header::LOCATION};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{sync::Mutex, time::sleep};

use crate::{
    catalog::Catalog,
    domain::{FixtureListing, PlanRequest, PlannerError, Skin, wear_info},
};

const DEFAULT_STEAM_MARKET_BASE: &str = "https://steamcommunity.com/market/listings/730/";
const DEFAULT_CACHE_TTL_SECONDS: u64 = 60;
const DEFAULT_MIN_REQUEST_INTERVAL_MS: u64 = 1_000;
const MAX_CANDIDATES_PER_SKIN: usize = 200;
const PAGE_SIZE: usize = 20;
const MAX_PAGES_PER_SKIN: usize = MAX_CANDIDATES_PER_SKIN / PAGE_SIZE;
const MAX_SKINS_PER_LIVE_PLAN: usize = 5;
const MAX_REQUESTS_PER_LIVE_PLAN: usize = 20;
const STEAM_USD_CURRENCY: u8 = 1;
const CS2_APP_ID: u64 = 730;

const WEAR_VARIANTS: [(&str, f32, f32); 5] = [
    ("Factory New", 0.0, 0.07),
    ("Minimal Wear", 0.07, 0.15),
    ("Field-Tested", 0.15, 0.38),
    ("Well-Worn", 0.38, 0.45),
    ("Battle-Scarred", 0.45, 1.0),
];

#[derive(Debug, Clone, Serialize)]
pub struct MarketStatus {
    pub provider: String,
    pub enabled: bool,
    pub cache_ttl_seconds: u64,
    pub minimum_request_interval_ms: u64,
    pub cached_searches: usize,
    pub max_candidates_per_skin: usize,
}

#[derive(Clone)]
pub enum MarketProvider {
    Disabled,
    SteamCommunityMarket(Arc<SteamCommunityMarketProvider>),
}

impl MarketProvider {
    pub fn from_environment() -> Result<Self, String> {
        match std::env::var("MARKET_PROVIDER")
            .unwrap_or_else(|_| "steam".to_owned())
            .to_lowercase()
            .as_str()
        {
            "" | "disabled" | "none" => Ok(Self::Disabled),
            "steam" | "steam_market" | "steam_community_market" => Ok(Self::SteamCommunityMarket(
                Arc::new(SteamCommunityMarketProvider::from_environment()?),
            )),
            provider => Err(format!(
                "unsupported MARKET_PROVIDER={provider}; supported values: disabled, steam"
            )),
        }
    }

    pub async fn listings_for_plan(
        &self,
        catalog: &Catalog,
        request: &PlanRequest,
    ) -> Result<Option<Vec<FixtureListing>>, PlannerError> {
        match self {
            Self::Disabled => Ok(None),
            Self::SteamCommunityMarket(provider) => {
                provider.fetch_for_plan(catalog, request).await.map(Some)
            }
        }
    }

    pub async fn status(&self) -> MarketStatus {
        match self {
            Self::Disabled => MarketStatus {
                provider: "disabled".to_owned(),
                enabled: false,
                cache_ttl_seconds: 0,
                minimum_request_interval_ms: 0,
                cached_searches: 0,
                max_candidates_per_skin: MAX_CANDIDATES_PER_SKIN,
            },
            Self::SteamCommunityMarket(provider) => provider.status().await,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SearchKey {
    skin_id: String,
    stattrak: bool,
}

#[derive(Debug, Clone)]
struct CachedSearch {
    fetched_at: Instant,
    listings: Vec<FixtureListing>,
}

enum MarketPageResponse {
    Page(SteamMarketPage),
    Redirect(Url),
}

type PageFetchFuture =
    Pin<Box<dyn Future<Output = Result<MarketPageResponse, PlannerError>> + Send>>;

/// The only live-network boundary of the Market provider.  Keeping it behind
/// this small interface lets parser, pagination, cache and optimizer tests use
/// fixed HTML fixtures without opening a TCP port or relying on Steam.
trait MarketPageFetcher: Send + Sync {
    fn fetch_page(&self, url: Url) -> PageFetchFuture;
}

struct HttpMarketPageFetcher {
    client: Client,
}

impl MarketPageFetcher for HttpMarketPageFetcher {
    fn fetch_page(&self, url: Url) -> PageFetchFuture {
        let client = self.client.clone();
        Box::pin(async move {
            let response = client
                .get(url)
                .header("accept", "text/html,application/xhtml+xml")
                .header("user-agent", "Floatcraft/0.1 Steam Community Market reader")
                .send()
                .await
                .map_err(|error| {
                    PlannerError::Catalog(format!("Steam Market listing request failed: {error}"))
                })?;
            let status = response.status();
            if status.is_redirection() {
                let location = response
                    .headers()
                    .get(LOCATION)
                    .and_then(|header| header.to_str().ok())
                    .and_then(|location| response.url().join(location).ok())
                    .ok_or_else(|| {
                        PlannerError::Catalog(
                            "Steam Market redirect has no valid destination".to_owned(),
                        )
                    })?;
                return Ok(MarketPageResponse::Redirect(location));
            }
            if !status.is_success() {
                return Err(PlannerError::Catalog(format!(
                    "Steam Market listing request returned HTTP {status} for {}",
                    response.url()
                )));
            }
            let html = response.text().await.map_err(|error| {
                PlannerError::Catalog(format!(
                    "Steam Market listing response could not be read: {error}"
                ))
            })?;
            parse_steam_market_page(&html)
                .map(MarketPageResponse::Page)
                .map_err(|error| {
                    PlannerError::Catalog(format!("Steam Market listing HTML is invalid: {error}"))
                })
        })
    }
}

/// Reads listings, raw floats and inspect payloads from the public
/// server-rendered Steam Community Market page.
/// No Steam account, session cookie or third-party marketplace is used.
pub struct SteamCommunityMarketProvider {
    page_fetcher: Arc<dyn MarketPageFetcher>,
    market_listing_base: Url,
    cache_ttl: Duration,
    minimum_request_interval: Duration,
    cache: Mutex<HashMap<SearchKey, CachedSearch>>,
    last_request_at: Mutex<Option<Instant>>,
}

impl SteamCommunityMarketProvider {
    fn from_environment() -> Result<Self, String> {
        let market_listing_base: Url = std::env::var("STEAM_MARKET_BASE_URL")
            .unwrap_or_else(|_| DEFAULT_STEAM_MARKET_BASE.to_owned())
            .parse()
            .map_err(|error| format!("STEAM_MARKET_BASE_URL must be a valid URL: {error}"))?;
        if !market_listing_base.path().ends_with('/') {
            return Err("STEAM_MARKET_BASE_URL must end with /".to_owned());
        }
        let cache_ttl = Duration::from_secs(env_u64(
            "MARKET_CACHE_TTL_SECS",
            DEFAULT_CACHE_TTL_SECONDS,
            1,
            3_600,
        ));
        let minimum_request_interval = Duration::from_millis(env_u64(
            "STEAM_MARKET_MIN_REQUEST_INTERVAL_MS",
            DEFAULT_MIN_REQUEST_INTERVAL_MS,
            100,
            60_000,
        ));
        let client = Client::builder()
            .timeout(Duration::from_secs(45))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .build()
            .map_err(|error| format!("cannot create Steam Market client: {error}"))?;
        Ok(Self {
            page_fetcher: Arc::new(HttpMarketPageFetcher { client }),
            market_listing_base,
            cache_ttl,
            minimum_request_interval,
            cache: Mutex::new(HashMap::new()),
            last_request_at: Mutex::new(None),
        })
    }

    #[cfg(test)]
    fn for_test(market_listing_base: Url, page_fetcher: Arc<dyn MarketPageFetcher>) -> Self {
        Self {
            page_fetcher,
            market_listing_base,
            cache_ttl: Duration::from_secs(60),
            minimum_request_interval: Duration::ZERO,
            cache: Mutex::new(HashMap::new()),
            last_request_at: Mutex::new(None),
        }
    }

    async fn status(&self) -> MarketStatus {
        MarketStatus {
            provider: "steam_community_market".to_owned(),
            enabled: true,
            cache_ttl_seconds: self.cache_ttl.as_secs(),
            minimum_request_interval_ms: self.minimum_request_interval.as_millis() as u64,
            cached_searches: self.cache.lock().await.len(),
            max_candidates_per_skin: MAX_CANDIDATES_PER_SKIN,
        }
    }

    async fn fetch_for_plan(
        &self,
        catalog: &Catalog,
        request: &PlanRequest,
    ) -> Result<Vec<FixtureListing>, PlannerError> {
        let target = catalog.skin(&request.target_skin_id).ok_or_else(|| {
            PlannerError::Validation(format!(
                "unknown target_skin_id: {}",
                request.target_skin_id
            ))
        })?;
        let candidate_skins = catalog.input_skins_for_variant(target, request.stattrak);
        if candidate_skins.len() > MAX_SKINS_PER_LIVE_PLAN {
            return Err(PlannerError::Catalog(format!(
                "Steam Market request budget exceeded: this plan needs {} input-skin searches, while the desktop safety limit is {MAX_SKINS_PER_LIVE_PLAN}. Disable live Market to calculate ideal_math, or narrow the target/owned inputs.",
                candidate_skins.len()
            )));
        }
        let mut listings = Vec::new();
        let mut remaining_pages = MAX_REQUESTS_PER_LIVE_PLAN;
        let candidate_count = candidate_skins.len();
        for (index, skin) in candidate_skins.into_iter().enumerate() {
            let skins_remaining = candidate_count - index;
            let page_budget = remaining_pages / skins_remaining;
            let result = self
                .fetch_for_skin_with_budget(skin, request.stattrak, page_budget, &mut listings)
                .await;
            if let Err(error) = result {
                if listings.is_empty() {
                    return Err(error);
                }
                break;
            }
            remaining_pages = remaining_pages.saturating_sub(page_budget);
        }
        listings.sort_by_key(|listing| (listing.price_cents, listing.id.clone()));
        let mut seen = HashSet::new();
        listings.retain(|listing| seen.insert(listing.id.clone()));
        Ok(listings)
    }

    #[cfg(test)]
    async fn fetch_for_skin(
        &self,
        skin: &Skin,
        stattrak: bool,
    ) -> Result<Vec<FixtureListing>, PlannerError> {
        let mut listings = Vec::new();
        let result = self
            .fetch_for_skin_with_budget(skin, stattrak, MAX_PAGES_PER_SKIN, &mut listings)
            .await;
        if listings.is_empty() {
            result?;
        }
        Ok(listings)
    }

    async fn fetch_for_skin_with_budget(
        &self,
        skin: &Skin,
        stattrak: bool,
        page_budget: usize,
        all_listings: &mut Vec<FixtureListing>,
    ) -> Result<(), PlannerError> {
        let key = SearchKey {
            skin_id: skin.id.clone(),
            stattrak,
        };
        if let Some(cached) = self.cache.lock().await.get(&key).cloned() {
            if cached.fetched_at.elapsed() < self.cache_ttl {
                all_listings.extend(cached.listings);
                return Ok(());
            }
        }
        if stattrak && !skin.stattrak_supported {
            return Ok(());
        }

        let mut listings = Vec::new();
        let result = self
            .collect_skin_pages(skin, stattrak, page_budget, &mut listings)
            .await;
        listings.sort_by_key(|listing| (listing.price_cents, listing.id.clone()));
        if result.is_ok() {
            self.cache.lock().await.insert(
                key,
                CachedSearch {
                    fetched_at: Instant::now(),
                    listings: listings.clone(),
                },
            );
        }
        all_listings.extend(listings);
        result
    }

    async fn collect_skin_pages(
        &self,
        skin: &Skin,
        stattrak: bool,
        page_budget: usize,
        listings: &mut Vec<FixtureListing>,
    ) -> Result<(), PlannerError> {
        let mut requests_remaining = page_budget.min(MAX_PAGES_PER_SKIN);
        let mut searches: VecDeque<_> = eligible_wears(skin)
            .into_iter()
            .map(|wear| (market_hash_name(skin, wear, stattrak), 0))
            .collect();
        let mut grouped = false;
        let mut seen = HashSet::new();
        while let Some((mut name, start)) = searches.pop_front() {
            let Some(page) = self
                .fetch_page(&name, start, stattrak, &mut requests_remaining)
                .await?
            else {
                break;
            };
            if let Some(returned) = page.start.filter(|&returned| returned != start) {
                return Err(PlannerError::Catalog(format!(
                    "Steam Market returned offset {returned} for requested offset {start}"
                )));
            }
            if !grouped
                && let Some(group) = page.group.filter(|group| group.members.contains(&name))
            {
                // An exact exterior can resolve to an unfiltered group that
                // already contains the other exteriors for the same skin.
                name = group.name;
                searches.clear();
                grouped = true;
            }

            for listing in page.listings {
                let Some(raw_float) = listing.raw_float() else {
                    continue;
                };
                if !raw_float.is_finite()
                    || raw_float < skin.min_float
                    || raw_float > skin.max_float
                {
                    continue;
                }
                let exact_name = market_hash_name(skin, wear_info(raw_float).name, stattrak);
                if listing.description.market_hash_name != exact_name
                    || (!grouped && name != exact_name)
                {
                    continue;
                }
                let Some(price_cents) = listing.buyer_price_cents() else {
                    continue;
                };
                let Some(inspect_link) = listing.inspect_link() else {
                    continue;
                };
                if !listing.has_valid_id() || !seen.insert(listing.listing_id.clone()) {
                    continue;
                }
                listings.push(FixtureListing {
                    market_url: self.market_url(&exact_name, &listing.listing_id)?,
                    id: listing.listing_id,
                    skin_id: skin.id.clone(),
                    float_value: raw_float,
                    price_cents,
                    source: "steam_community_market".to_owned(),
                    inspect_link: Some(inspect_link),
                });
                if listings.len() == MAX_CANDIDATES_PER_SKIN {
                    break;
                }
            }
            if listings.len() == MAX_CANDIDATES_PER_SKIN || requests_remaining == 0 {
                break;
            }
            if page.more && page.row_count > 0 {
                searches.push_back((name, start + page.row_count));
            }
        }
        Ok(())
    }

    fn listing_page_url(&self, market_hash_name: &str) -> Result<Url, PlannerError> {
        let mut url = self.market_listing_base.clone();
        url.path_segments_mut()
            .map_err(|_| {
                PlannerError::Catalog(
                    "Steam Market base URL cannot accept path segments".to_owned(),
                )
            })?
            .pop_if_empty()
            .push(market_hash_name);
        Ok(url)
    }

    fn market_url(&self, market_hash_name: &str, listing_id: &str) -> Result<String, PlannerError> {
        let mut url = self.listing_page_url(market_hash_name)?;
        // The Market page is the purchase surface.  `listing` lets the
        // browser-side Market UI retain the selected concrete listing when
        // Steam supports it; the normal page still works if it ignores it.
        url.query_pairs_mut()
            .append_pair("buy", "1")
            .append_pair("listing", listing_id);
        Ok(url.to_string())
    }

    async fn fetch_page(
        &self,
        market_hash_name: &str,
        start: usize,
        stattrak: bool,
        requests_remaining: &mut usize,
    ) -> Result<Option<SteamMarketPage>, PlannerError> {
        let mut url = market_search_url(self.listing_page_url(market_hash_name)?, start, stattrak);
        while *requests_remaining > 0 {
            self.wait_for_rate_limit().await;
            *requests_remaining -= 1;
            match self.page_fetcher.fetch_page(url.clone()).await? {
                MarketPageResponse::Page(page) => return Ok(Some(page)),
                MarketPageResponse::Redirect(location) => {
                    let location = market_search_url(location, start, stattrak);
                    if location.origin() != url.origin() || location == url {
                        return Err(PlannerError::Catalog(
                            "Steam Market redirect has an unexpected destination".to_owned(),
                        ));
                    }
                    url = location;
                }
            }
        }
        Ok(None)
    }

    async fn wait_for_rate_limit(&self) {
        let mut last_request_at = self.last_request_at.lock().await;
        if let Some(last) = *last_request_at {
            let elapsed = last.elapsed();
            if elapsed < self.minimum_request_interval {
                sleep(self.minimum_request_interval - elapsed).await;
            }
        }
        *last_request_at = Some(Instant::now());
    }
}

fn market_search_url(mut url: Url, start: usize, stattrak: bool) -> Url {
    let other_parameters: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| {
            !matches!(
                key.as_ref(),
                "start" | "currency" | "language" | "category_Quality"
            )
        })
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    url.query_pairs_mut()
        .clear()
        .extend_pairs(other_parameters)
        .append_pair("start", &start.to_string())
        .append_pair("currency", &STEAM_USD_CURRENCY.to_string())
        .append_pair("language", "english")
        .append_pair(
            "category_Quality",
            if stattrak { "strange" } else { "normal" },
        );
    url
}

fn eligible_wears(skin: &Skin) -> Vec<&'static str> {
    WEAR_VARIANTS
        .iter()
        .filter(|(_, lower, upper)| {
            (skin.min_float < *upper || *upper == 1.0) && skin.max_float >= *lower
        })
        .map(|(name, _, _)| *name)
        .collect()
}

fn market_hash_name(skin: &Skin, wear: &str, stattrak: bool) -> String {
    let prefix = if stattrak { "StatTrak™ " } else { "" };
    format!("{prefix}{} ({wear})", skin.name)
}

fn env_u64(name: &str, default: u64, minimum: u64, maximum: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
        .clamp(minimum, maximum)
}

#[derive(Debug)]
struct SteamMarketPage {
    more: bool,
    start: Option<usize>,
    row_count: usize,
    listings: Vec<SteamListing>,
    group: Option<MarketGroup>,
}

#[derive(Debug)]
struct MarketGroup {
    name: String,
    members: HashSet<String>,
}

#[derive(Deserialize)]
struct SteamMarketPageData {
    #[serde(default)]
    more: bool,
    start: Option<usize>,
    listings: Vec<Value>,
}

#[derive(Debug, Deserialize)]
struct SteamListing {
    #[serde(rename = "listingid")]
    listing_id: String,
    #[serde(rename = "eCurrency")]
    currency: u8,
    #[serde(rename = "unPrice")]
    price_cents: u64,
    #[serde(rename = "unFee")]
    fee_cents: u64,
    description: SteamDescription,
    asset: SteamAsset,
}

impl SteamListing {
    fn has_valid_id(&self) -> bool {
        self.listing_id.bytes().all(|byte| byte.is_ascii_digit())
            && self.listing_id.parse::<u64>().is_ok_and(|id| id > 0)
    }

    fn buyer_price_cents(&self) -> Option<u64> {
        if self.currency != STEAM_USD_CURRENCY {
            return None;
        }
        self.price_cents
            .checked_add(self.fee_cents)
            .filter(|&total| total > 0)
    }

    fn raw_float(&self) -> Option<f32> {
        self.asset
            .asset_properties
            .iter()
            .find(|property| property.property_id == 2)
            .and_then(|property| property.float_value)
            .map(|value| value as f32)
    }

    fn inspect_link(&self) -> Option<String> {
        const INSPECT_TEMPLATE: &str = "steam://run/730//+csgo_econ_action_preview%20%propid:6%";
        let action = self
            .description
            .market_actions
            .iter()
            .find(|action| action.link == INSPECT_TEMPLATE)?;
        let value = self
            .asset
            .asset_properties
            .iter()
            .find(|property| property.property_id == 6)
            .and_then(|property| property.string_value.as_deref())
            .filter(|value| {
                !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_hexdigit())
            })?;
        Some(action.link.replace("%propid:6%", value))
    }
}

#[derive(Debug, Deserialize)]
struct SteamDescription {
    market_hash_name: String,
    #[serde(default)]
    market_actions: Vec<SteamMarketAction>,
}

#[derive(Debug, Deserialize)]
struct SteamMarketAction {
    link: String,
}

#[derive(Debug, Deserialize)]
struct SteamAsset {
    #[serde(default)]
    asset_properties: Vec<SteamAssetProperty>,
}

#[derive(Debug, Deserialize)]
struct SteamAssetProperty {
    #[serde(rename = "propertyid")]
    property_id: u32,
    #[serde(default)]
    float_value: Option<f64>,
    #[serde(default)]
    string_value: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ValveSsrData {
    render_context: SteamRenderContext,
    #[serde(default)]
    loader_data: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SteamRenderContext {
    query_data: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SteamMarketLoader {
    appid: u64,
    listing_query: Value,
}

fn parse_steam_market_page(html: &str) -> Result<SteamMarketPage, String> {
    let script = valve_ssr_data(html);
    let (context, listing_query) = if let Some(script) = script {
        let ssr: ValveSsrData = serde_json::from_str(script)
            .map_err(|error| format!("cannot decode the valve-ssr-data script: {error}"))?;
        let listing_query = ssr
            .loader_data
            .iter()
            .filter_map(|loader| serde_json::from_str::<SteamMarketLoader>(loader).ok())
            .find(|loader| loader.appid == CS2_APP_ID)
            .map(|loader| loader.listing_query);
        (ssr.render_context, listing_query)
    } else {
        (legacy_render_context(html)?, None)
    };
    let query_data: Value = serde_json::from_str(&context.query_data)
        .map_err(|error| format!("cannot decode Market queryData: {error}"))?;
    let queries = query_data
        .get("queries")
        .and_then(Value::as_array)
        .ok_or_else(|| "SSR queryData has no queries".to_owned())?;
    let mut market_queries = queries.iter().filter_map(|query| {
        let [kind, params] = query.get("queryKey")?.as_array()?.as_slice() else {
            return None;
        };
        (kind.as_str() == Some("market_item_search")
            && params.get("appid")?.as_u64() == Some(CS2_APP_ID)
            && listing_query
                .as_ref()
                .is_none_or(|expected| expected == params))
        .then_some((query, params))
    });
    let market_query = market_queries.next();
    if market_queries.next().is_some() {
        return Err("multiple matching Market listing queries in SSR queryData".to_owned());
    }
    let (page, group) = if let Some((query, params)) = market_query {
        (
            query.pointer("/state/data/pages/0"),
            market_group(queries, params),
        )
    } else if script.is_none() {
        let mut pages = queries.iter().filter_map(|query| {
            query
                .pointer("/state/data/pages/0")
                .filter(|page| page.get("listings").is_some())
        });
        let page = pages.next();
        if pages.next().is_some() {
            return Err("multiple legacy Market listings pages in SSR queryData".to_owned());
        }
        (page, None)
    } else {
        (None, None)
    };
    let page =
        page.ok_or_else(|| "Market listings page is absent from SSR queryData".to_owned())?;
    let page = SteamMarketPageData::deserialize(page)
        .map_err(|error| format!("cannot decode Market listings page: {error}"))?;
    if market_query.is_some() && page.start.is_none() {
        return Err("Market listings page has no offset".to_owned());
    }
    Ok(SteamMarketPage {
        more: page.more,
        start: page.start,
        row_count: page.listings.len(),
        listings: page
            .listings
            .into_iter()
            .filter_map(|row| serde_json::from_value(row).ok())
            .collect(),
        group,
    })
}

fn market_group(queries: &[Value], params: &Value) -> Option<MarketGroup> {
    let name = params.get("strItemName")?.as_str()?;
    if !params
        .get("filters")?
        .as_object()?
        .keys()
        .all(|key| key == "Quality")
        || !params.get("accessoryFilters")?.as_object()?.is_empty()
        || !params.get("propertyFilters")?.as_object()?.is_empty()
    {
        return None;
    }
    let members: HashSet<_> = queries
        .iter()
        .filter_map(|query| {
            let [market, kind, appid, hash_name] = query.get("queryKey")?.as_array()?.as_slice()
            else {
                return None;
            };
            if market.as_str() != Some("market")
                || kind.as_str() != Some("description")
                || appid.as_u64() != Some(CS2_APP_ID)
                || query
                    .pointer("/state/data/market_bucket_group_id")?
                    .as_str()
                    != Some(name)
            {
                return None;
            }
            Some(hash_name.as_str()?.to_owned())
        })
        .collect();
    (!members.is_empty()).then(|| MarketGroup {
        name: name.to_owned(),
        members,
    })
}

fn valve_ssr_data(html: &str) -> Option<&str> {
    for (offset, _) in html.match_indices("<script") {
        let (tag, body) = html[offset + "<script".len()..].split_once('>')?;
        if tag
            .split_ascii_whitespace()
            .any(|attribute| matches!(attribute, r#"id="valve-ssr-data""# | "id='valve-ssr-data'"))
        {
            return body.split_once("</script>").map(|(script, _)| script);
        }
    }
    None
}

fn legacy_render_context(html: &str) -> Result<SteamRenderContext, String> {
    const MARKER: &str = "window.SSR.renderContext=JSON.parse(";
    let start = html
        .find(MARKER)
        .ok_or_else(|| "SSR render context is absent".to_owned())?
        + MARKER.len();
    let literal = extract_json_string_literal(&html[start..])?;
    let mut context: Value = serde_json::from_str(literal)
        .map_err(|error| format!("cannot decode SSR string literal: {error}"))?;
    // The legacy script can wrap its serialized render context twice.
    for _ in 0..2 {
        let Some(serialized) = context.as_str() else {
            break;
        };
        context = serde_json::from_str(serialized)
            .map_err(|error| format!("cannot decode nested SSR context: {error}"))?;
    }
    serde_json::from_value(context)
        .map_err(|error| format!("cannot decode the legacy SSR render context: {error}"))
}

fn extract_json_string_literal(input: &str) -> Result<&str, String> {
    let bytes = input.as_bytes();
    if bytes.first() != Some(&b'\"') {
        return Err("SSR JSON.parse does not start with a string literal".to_owned());
    }
    let mut escaped = false;
    for (index, byte) in bytes.iter().enumerate().skip(1) {
        if escaped {
            escaped = false;
        } else if *byte == b'\\' {
            escaped = true;
        } else if *byte == b'\"' {
            return Ok(&input[..=index]);
        }
    }
    Err("SSR JSON string literal is not terminated".to_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use super::*;
    use crate::domain::{PlanningPriority, TargetConstraint};
    use serde_json::json;

    struct FixturePageFetcher {
        pages: HashMap<usize, String>,
        calls: StdMutex<Vec<Url>>,
        first_redirect: Option<Url>,
    }

    impl FixturePageFetcher {
        fn new(pages: HashMap<usize, String>) -> Arc<Self> {
            Arc::new(Self {
                pages,
                calls: StdMutex::new(Vec::new()),
                first_redirect: None,
            })
        }
    }

    impl MarketPageFetcher for FixturePageFetcher {
        fn fetch_page(&self, url: Url) -> PageFetchFuture {
            let start = parameter(&url, "start").unwrap().parse().unwrap();
            let mut calls = self.calls.lock().unwrap();
            calls.push(url);
            if calls.len() == 1
                && let Some(location) = self.first_redirect.clone()
            {
                return Box::pin(async move { Ok(MarketPageResponse::Redirect(location)) });
            }
            let html = self.pages.get(&start).cloned();
            Box::pin(async move {
                let html = html.ok_or_else(|| {
                    PlannerError::Catalog(format!("fixture HTTP 429 at start={start}"))
                })?;
                parse_steam_market_page(&html)
                    .map(MarketPageResponse::Page)
                    .map_err(PlannerError::Catalog)
            })
        }
    }

    fn parameter(url: &Url, name: &str) -> Option<String> {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    }

    #[tokio::test]
    async fn steam_provider_parses_html_price_float_and_inspect_link_and_uses_cache() {
        let skin = test_skin(0.45, 1.0);
        let item = market_hash_name(&skin, "Battle-Scarred", false);
        let good_id = "466650427919432759";
        let valid = listing(good_id, &item, 0.55, 1222, 183, "ABCDEF");
        let mut foreign_currency = listing("1", &item, 0.55, 1, 1, "ABCDEF");
        foreign_currency["eCurrency"] = json!(3);
        let mut missing_currency = listing("2", &item, 0.55, 1, 1, "ABCDEF");
        missing_currency
            .as_object_mut()
            .unwrap()
            .remove("eCurrency");
        let mut missing_fee = listing("3", &item, 0.55, 1, 1, "ABCDEF");
        missing_fee.as_object_mut().unwrap().remove("unFee");
        let fetcher = FixturePageFetcher::new(HashMap::from([(
            0,
            steam_html(
                &item,
                0,
                false,
                vec![
                    valid,
                    foreign_currency,
                    missing_currency,
                    missing_fee,
                    listing("4", &item, 0.55, 0, 0, "ABCDEF"),
                    listing("5", &item, 0.55, u64::MAX, 1, "ABCDEF"),
                    listing("6", &item, 0.10, 1, 1, "ABCDEF"),
                    listing("7", "Other (Battle-Scarred)", 0.55, 1, 1, "ABCDEF"),
                    listing("8", &item, 0.55, 1, 1, ""),
                    listing("fake-id", &item, 0.55, 1, 1, "ABCDEF"),
                ],
            ),
        )]));
        let provider = SteamCommunityMarketProvider::for_test(
            "https://fixture.test/market/listings/730/".parse().unwrap(),
            fetcher.clone(),
        );

        let first = provider.fetch_for_skin(&skin, false).await.unwrap();
        let second = provider.fetch_for_skin(&skin, false).await.unwrap();

        let calls = fetcher.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            parameter(&calls[0], "category_Quality").as_deref(),
            Some("normal")
        );
        assert_eq!(parameter(&calls[0], "currency").as_deref(), Some("1"));
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, good_id);
        assert_eq!(first[0].float_value.to_bits(), 0.55_f32.to_bits());
        assert_eq!(first[0].price_cents, 1405);
        assert_eq!(
            first[0].inspect_link.as_deref(),
            Some("steam://run/730//+csgo_econ_action_preview%20ABCDEF")
        );
        assert!(first[0].market_url.contains("buy=1"));
        assert_eq!(second[0].id, good_id);
    }

    #[test]
    fn parser_rejects_an_ssr_page_without_listing_context() {
        let error = parse_steam_market_page("<html><body>no SSR data</body></html>").unwrap_err();
        assert_eq!(error, "SSR render context is absent");
    }

    #[test]
    fn parser_accepts_legacy_render_context() {
        let query_data = json!({"queries": [{"state": {"data": {"pages": [{
            "more": false,
            "listings": [listing("1", "Input (Battle-Scarred)", 0.55, 100, 15, "ABCDEF")],
        }]}}}]})
        .to_string();
        let context = json!({"queryData": query_data}).to_string();
        let literal = serde_json::to_string(&context).unwrap();
        let page = parse_steam_market_page(&format!(
            "<script>window.SSR.renderContext=JSON.parse({literal});</script>"
        ))
        .unwrap();
        assert_eq!(page.row_count, 1);
        assert_eq!(page.listings[0].buyer_price_cents(), Some(115));
    }

    #[tokio::test]
    async fn steam_provider_paginates_a_group_and_checks_exact_stattrak_exteriors() {
        let skin = test_skin(0.15, 1.0);
        let field_tested = market_hash_name(&skin, "Field-Tested", true);
        let battle_scarred = market_hash_name(&skin, "Battle-Scarred", true);
        let members = &[field_tested.as_str(), battle_scarred.as_str()];
        let group = "G1807208A033004";
        let duplicate = listing("1", &field_tested, 0.20, 500, 10, "ABCD");
        let pages = HashMap::from([
            (
                0,
                market_html(
                    group,
                    0,
                    true,
                    json!({}),
                    vec![
                        duplicate.clone(),
                        listing("2", "Input (Field-Tested)", 0.20, 10, 1, "ABCD"),
                        listing("3", &battle_scarred, 0.20, 10, 1, "ABCD"),
                        json!({"listingid": "4"}),
                    ],
                    members,
                ),
            ),
            (
                4,
                market_html(
                    group,
                    4,
                    false,
                    json!({"Quality": ["strange"]}),
                    vec![
                        duplicate,
                        listing("5", "StatTrak™ Other (Battle-Scarred)", 0.55, 10, 1, "ABCD"),
                        listing("6", &battle_scarred, 0.55, 100, 15, "ABCD"),
                    ],
                    members,
                ),
            ),
        ]);
        let fetcher = FixturePageFetcher::new(pages);
        let provider = SteamCommunityMarketProvider::for_test(
            "https://fixture.test/market/listings/730/".parse().unwrap(),
            fetcher.clone(),
        );
        let listings = provider.fetch_for_skin(&skin, true).await.unwrap();

        assert_eq!(
            listings
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["6", "1"]
        );
        let calls = fetcher.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0].path(),
            provider.listing_page_url(&field_tested).unwrap().path()
        );
        assert_eq!(
            calls[1].path(),
            provider.listing_page_url(group).unwrap().path()
        );
        assert_eq!(parameter(&calls[1], "start").as_deref(), Some("4"));
        assert!(
            calls
                .iter()
                .all(|url| parameter(url, "category_Quality").as_deref() == Some("strange"))
        );
    }

    #[tokio::test]
    async fn steam_provider_spends_a_fixed_budget_across_exteriors() {
        let skin = test_skin(0.0, 1.0);
        let item = market_hash_name(&skin, "Factory New", false);
        let fetcher = FixturePageFetcher::new(HashMap::from([
            (
                0,
                steam_html(
                    &item,
                    0,
                    true,
                    vec![listing("1", &item, 0.04, 100, 15, "ABCD")],
                ),
            ),
            (
                1,
                steam_html(
                    &item,
                    1,
                    true,
                    vec![listing("1", &item, 0.04, 100, 15, "ABCD")],
                ),
            ),
        ]));
        let provider = SteamCommunityMarketProvider::for_test(
            "https://fixture.test/market/listings/730/".parse().unwrap(),
            fetcher.clone(),
        );
        let mut listings = Vec::new();
        provider
            .fetch_for_skin_with_budget(&skin, false, 6, &mut listings)
            .await
            .unwrap();

        let calls = fetcher.calls.lock().unwrap();
        assert_eq!(calls.len(), 6);
        assert_eq!(
            calls[..5]
                .iter()
                .map(Url::path)
                .collect::<HashSet<_>>()
                .len(),
            5
        );
        assert!(
            calls[..5]
                .iter()
                .all(|url| parameter(url, "start").as_deref() == Some("0"))
        );
        assert_eq!(parameter(&calls[5], "start").as_deref(), Some("1"));
        assert_eq!(calls[0].path(), calls[5].path());
        assert_eq!(listings.len(), 1);
    }

    #[tokio::test]
    async fn steam_provider_charges_redirects_to_the_request_budget() {
        for budget in [1, 2] {
            let skin = test_skin(0.45, 1.0);
            let item = market_hash_name(&skin, "Battle-Scarred", false);
            let fetcher = Arc::new(FixturePageFetcher {
                pages: HashMap::from([(
                    0,
                    steam_html(
                        &item,
                        0,
                        true,
                        vec![listing("1", &item, 0.55, 100, 15, "ABCD")],
                    ),
                )]),
                calls: StdMutex::new(Vec::new()),
                first_redirect: Some(
                    "https://fixture.test/market/listings/730/redirect"
                        .parse()
                        .unwrap(),
                ),
            });
            let provider = SteamCommunityMarketProvider::for_test(
                "https://fixture.test/market/listings/730/".parse().unwrap(),
                fetcher.clone(),
            );
            let mut listings = Vec::new();
            provider
                .fetch_for_skin_with_budget(&skin, false, budget, &mut listings)
                .await
                .unwrap();
            let calls = fetcher.calls.lock().unwrap();
            assert_eq!(calls.len(), budget);
            assert_eq!(listings.len(), budget - 1);
            assert!(
                calls
                    .iter()
                    .all(|url| parameter(url, "category_Quality").as_deref() == Some("normal"))
            );
        }
    }

    #[tokio::test]
    async fn steam_provider_preserves_prior_rows_after_a_failed_page_and_skips_the_cache() {
        let skin = test_skin(0.45, 1.0);
        let item = market_hash_name(&skin, "Battle-Scarred", false);
        let fetcher = FixturePageFetcher::new(HashMap::from([(
            0,
            steam_html(
                &item,
                0,
                true,
                vec![listing("1", &item, 0.55, 100, 15, "ABCD")],
            ),
        )]));
        let provider = SteamCommunityMarketProvider::for_test(
            "https://fixture.test/market/listings/730/".parse().unwrap(),
            fetcher.clone(),
        );
        let listings = provider.fetch_for_skin(&skin, false).await.unwrap();
        assert_eq!(listings.len(), 1);
        assert_eq!(fetcher.calls.lock().unwrap().len(), 2);
        assert_eq!(provider.status().await.cached_searches, 0);

        let empty_fetcher = FixturePageFetcher::new(HashMap::new());
        let provider = SteamCommunityMarketProvider::for_test(
            "https://fixture.test/market/listings/730/".parse().unwrap(),
            empty_fetcher.clone(),
        );
        let error = provider.fetch_for_skin(&skin, false).await.unwrap_err();
        assert!(error.to_string().contains("HTTP 429"));
        assert_eq!(empty_fetcher.calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn steam_provider_collects_up_to_two_hundred_exact_candidates() {
        let item = market_hash_name(&test_skin(0.45, 1.0), "Battle-Scarred", false);
        let pages = (0..MAX_CANDIDATES_PER_SKIN)
            .step_by(PAGE_SIZE)
            .map(|start| {
                let entries = (start..start + PAGE_SIZE)
                    .map(|index| {
                        listing(
                            &(index + 1).to_string(),
                            &item,
                            0.5 + (index as f64 / 10_000.0),
                            index as u64 + 1,
                            0,
                            "ABCDEF",
                        )
                    })
                    .collect::<Vec<_>>();
                (start, steam_html(&item, start, true, entries))
            })
            .collect();
        let fetcher = FixturePageFetcher::new(pages);
        let provider = SteamCommunityMarketProvider::for_test(
            "https://fixture.test/market/listings/730/".parse().unwrap(),
            fetcher.clone(),
        );

        let listings = provider
            .fetch_for_skin(&test_skin(0.45, 1.0), false)
            .await
            .unwrap();

        assert_eq!(fetcher.calls.lock().unwrap().len(), MAX_PAGES_PER_SKIN);
        assert_eq!(listings.len(), MAX_CANDIDATES_PER_SKIN);
        assert_eq!(listings.first().unwrap().id, "1");
        assert_eq!(listings.last().unwrap().id, "200");
    }

    #[tokio::test]
    async fn plan_fetches_only_eligible_input_skins_from_steam() {
        let catalog = Catalog::from_upstream_snapshot(
            br#"[
              {"id":"input","name":"Input","min_float":0.45,"max_float":1.0,"rarity":{"id":"rarity_legendary_weapon"},"stattrak":true,"collections":[{"id":"collection-test","name":"Test"}]},
              {"id":"target","name":"Target","min_float":0.0,"max_float":1.0,"rarity":{"id":"rarity_ancient_weapon"},"stattrak":true,"collections":[{"id":"collection-test","name":"Test"}]}
            ]"#,
            "test",
            "now".to_owned(),
        )
        .unwrap();
        let input = catalog.skin("collection-test/input").unwrap();
        let item = market_hash_name(input, "Battle-Scarred", false);
        let fetcher = FixturePageFetcher::new(HashMap::from([(
            0,
            steam_html(
                &item,
                0,
                false,
                vec![listing("1", &item, 0.55, 100, 15, "ABCDEF")],
            ),
        )]));
        let provider = SteamCommunityMarketProvider::for_test(
            "https://fixture.test/market/listings/730/".parse().unwrap(),
            fetcher,
        );
        let request = PlanRequest {
            target_skin_id: "collection-test/target".to_owned(),
            target: TargetConstraint::Exact { value: 0.5 },
            delta: 0.0001,
            stattrak: false,
            owned_inputs: Vec::new(),
            priority: PlanningPriority::Cheapest,
            listing_limit: Some(200),
        };

        let listings = provider.fetch_for_plan(&catalog, &request).await.unwrap();
        assert_eq!(listings.len(), 1);
        assert_eq!(listings[0].skin_id, "collection-test/input");
    }

    fn test_skin(min_float: f32, max_float: f32) -> Skin {
        Skin {
            id: "collection-test/input".to_owned(),
            name: "Input".to_owned(),
            collection_id: "collection-test".to_owned(),
            collection_name: "Test".to_owned(),
            rarity: crate::domain::Rarity::Classified,
            min_float,
            max_float,
            stattrak_supported: true,
            def_index: None,
            paint_index: None,
        }
    }

    fn listing(
        id: &str,
        market_hash_name: &str,
        float_value: f64,
        price: u64,
        fee: u64,
        inspect_payload: &str,
    ) -> Value {
        json!({
          "listingid": id,
          "eCurrency": 1,
          "unPrice": price,
          "unFee": fee,
          "unPricePerUnit": 1,
          "unFeePerUnit": 1,
          "strSubtotal": "$14.05",
          "description": {
            "market_hash_name": market_hash_name,
            "market_actions": [{"link":"steam://run/730//+csgo_econ_action_preview%20%propid:6%"}]
          },
          "asset": {"asset_properties": [
            {"propertyid": 2, "float_value": float_value},
            {"propertyid": 6, "string_value": inspect_payload}
          ]}
        })
    }

    fn steam_html(name: &str, start: usize, more: bool, rows: Vec<Value>) -> String {
        market_html(name, start, more, json!({}), rows, &[])
    }

    fn market_html(
        name: &str,
        start: usize,
        more: bool,
        filters: Value,
        rows: Vec<Value>,
        group_members: &[&str],
    ) -> String {
        let params = json!({
            "appid": 730, "strItemName": name, "start": start, "filters": filters,
            "accessoryFilters": {}, "propertyFilters": {},
        });
        let mut queries = vec![
            json!({"queryKey": ["market_item_search", {
                "appid": 730, "strItemName": "Other", "start": start,
                "filters": {}, "accessoryFilters": {}, "propertyFilters": {},
            }], "state": {"data": {"pages": [{"start": start, "more": false, "listings": []}]}}}),
            json!({"queryKey": ["market_item_search", params], "state": {"data": {
                "pageParams": [0], "pages": [{
                    "start": start, "more": more, "total_count": 937, "listings": rows, "facets": [],
                }]
            }}}),
        ];
        queries.extend(group_members.iter().map(|hash_name| {
            json!({
                "queryKey": ["market", "description", 730, hash_name],
                "state": {"data": {"market_bucket_group_id": name, "market_hash_name": hash_name}}
            })
        }));
        let ssr = json!({
            "renderContext": {"queryData": json!({"queries": queries}).to_string()},
            "loaderData": ["true", &json!({"appid": 730, "listingQuery": params}).to_string()],
        });
        format!(
            r#"<script type="application/json" id="valve-ssr-data" nonce="test">{ssr}</script>"#
        )
    }
}
