//! Steam gem purchases without the Steamworks SDK: browser sign-in (OpenID) and
//! the web form of ISteamMicroTxn. The Steam build wraps this in the same
//! interface as the Jest SDK (sow-native/steam/steam_sdk.js), so the menu, the
//! gem ladder and the delivery in `/store/jest/purchases` are Jest's.
//!
//! No order is stored here: Steam keeps them, and `settlement_worker` reads
//! Steam's report to deliver what a client could not and to take back refunds.

use super::*;
use sow_data::jest::{JestConfig, JestPlayer, JestPurchase};

type SteamResult<T> = Result<T, String>;

/// Steam cannot renew the proof by itself, so it outlives Jest's; then the player signs in again.
const PLAYER_TOKEN_MAX_AGE_SECS: u64 = 180 * 24 * 60 * 60;
const REPORT_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// How far back the first report after a start looks. Reports list by last update.
const REPORT_LOOKBACK_SECS: u64 = 30 * 24 * 60 * 60;
const REPORT_PAGE: usize = 1_000;
const OPENID_ENDPOINT: &str = "https://steamcommunity.com/openid/login";
const OPENID_ID_PREFIX: &str = "https://steamcommunity.com/openid/id/";

pub struct SteamConfig {
    signer: JestConfig,
    key: String,
    sandbox: bool,
    api_origin: String,
    openid_endpoint: String,
    http: reqwest::Client,
}

struct Order {
    id: String,
    steam_id: String,
    status: String,
    product: Option<String>,
    updated: String,
}

impl Order {
    fn reversed(&self) -> bool {
        // Orders carry one item, so a partial refund is a whole one.
        matches!(
            self.status.as_str(),
            "Refunded"
                | "PartialRefund"
                | "Chargedback"
                | "RefundedSuspectedFraud"
                | "RefundedFriendlyFraud"
        )
    }
}

/// Steam writes the same number as text or as a number depending on the method.
fn text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

/// The item id Steam reports back is the pack's gem amount.
fn product_for_item(item_id: &str) -> Option<String> {
    let gems = item_id.parse::<u64>().ok()?;
    sow_data::commerce::jest_gem_bundles()
        .into_iter()
        .find(|bundle| bundle.gems == gems)
        .map(|bundle| bundle.product_id)
}

fn parse_order(value: &serde_json::Value) -> Order {
    let items = &value["items"];
    let item = items.get(0).unwrap_or(items);
    Order {
        id: text(&value["orderid"]),
        steam_id: text(&value["steamid"]),
        status: text(&value["status"]),
        product: product_for_item(&text(&item["itemid"])),
        updated: text(&value["time"]),
    }
}

/// What the player reads on Steam's or Stripe's page, and the language code Steam expects.
pub(crate) fn item_description(language: &str, gems: u64) -> (&'static str, String) {
    match language {
        "ar" => ("ar", format!("{gems} المجوهرات")),
        "de" => ("de", format!("{gems} Edelsteine")),
        "es" => ("es", format!("{gems} gemas")),
        "fr" => ("fr", format!("{gems} gemmes")),
        "id" => ("id", format!("{gems} permata")),
        "it" => ("it", format!("{gems} gemme")),
        "ja" => ("ja", format!("{gems} ジェムス")),
        "ko" => ("ko", format!("보석 {gems}개")),
        "pt-br" => ("pt", format!("{gems} gemas")),
        "ru" => ("ru", format!("{gems} драгоценные камни")),
        "tr" => ("tr", format!("{gems} mücevher")),
        "vi" => ("vi", format!("{gems} Đá quý")),
        "zh-cn" => ("zh", format!("{gems} 宝石")),
        _ => ("en", format!("{gems} gems")),
    }
}

fn rfc3339(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let second = unix % 86_400;
    // Days to civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        second / 3_600,
        second % 3_600 / 60,
        second % 60
    )
}

impl SteamConfig {
    /// `SOW_STEAM_APP_ID` + `SOW_STEAM_PUBLISHER_KEY`; `None` when Steam is not configured.
    /// `SOW_STEAM_SANDBOX=1` uses Steam's test checkout, which delivers gems without charging:
    /// for PTR only. `SOW_STEAM_API_ORIGIN` and `SOW_STEAM_OPENID_ENDPOINT` point at a stand-in.
    pub fn from_env() -> Option<Result<Self, String>> {
        let var = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let (app_id, key) = match (var("SOW_STEAM_APP_ID"), var("SOW_STEAM_PUBLISHER_KEY")) {
            (Some(app_id), Some(key)) => (app_id, key),
            (None, None) => return None,
            _ => {
                return Some(Err(
                    "set both SOW_STEAM_APP_ID and SOW_STEAM_PUBLISHER_KEY, or neither".into(),
                ));
            }
        };
        if app_id.parse::<u32>().is_err() {
            return Some(Err("SOW_STEAM_APP_ID must be a number".into()));
        }
        let http = match reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
        {
            Ok(http) => http,
            Err(error) => return Some(Err(error.to_string())),
        };
        let secret = blake3::derive_key("shackles-of-war steam signed payloads v1", key.as_bytes());
        Some(Ok(Self {
            signer: JestConfig::self_signed("steam", app_id, secret, PLAYER_TOKEN_MAX_AGE_SECS),
            key,
            sandbox: var("SOW_STEAM_SANDBOX").as_deref() == Some("1"),
            api_origin: var("SOW_STEAM_API_ORIGIN")
                .unwrap_or_else(|| "https://partner.steam-api.com".into()),
            openid_endpoint: var("SOW_STEAM_OPENID_ENDPOINT")
                .unwrap_or_else(|| OPENID_ENDPOINT.into()),
            http,
        }))
    }

    /// One ISteamMicroTxn call; returns `response.params`.
    async fn call(
        &self,
        method: &str,
        post: bool,
        params: &[(&str, String)],
    ) -> SteamResult<serde_json::Value> {
        let interface = if self.sandbox { "ISteamMicroTxnSandbox" } else { "ISteamMicroTxn" };
        let url = format!("{}/{interface}/{method}/", self.api_origin);
        let mut form = vec![("key", self.key.clone()), ("appid", self.signer.game_id.clone())];
        form.extend(params.iter().cloned());
        let request = if post {
            self.http.post(url).form(&form)
        } else {
            self.http.get(url).query(&form)
        };
        // reqwest errors print the URL, and a GET carries the key in it.
        let response = request
            .send()
            .await
            .map_err(|error| format!("{method}: {}", error.without_url()))?;
        let status = response.status();
        let body = response
            .json::<serde_json::Value>()
            .await
            .map_err(|error| format!("{method}: HTTP {status}: {}", error.without_url()))?;
        let response = &body["response"];
        if response["result"].as_str() != Some("OK") {
            // The error sits beside or inside params depending on the method.
            let error = response
                .get("error")
                .or_else(|| response["params"].get("error"))
                .cloned()
                .unwrap_or_default();
            return Err(format!(
                "{method}: HTTP {status}: {} {}",
                text(&error["errorcode"]),
                text(&error["errordesc"])
            ));
        }
        Ok(response["params"].clone())
    }

    /// Check the address Steam sent the player's browser back to; returns the SteamID.
    async fn verify_login(&self, query: &str) -> SteamResult<String> {
        let parsed = reqwest::Url::parse(&format!("http://127.0.0.1/?{query}"))
            .map_err(|_| "Steam sign-in answer is not a query")?;
        let mut fields = HashMap::new();
        for (name, value) in parsed.query_pairs().into_owned() {
            if name.starts_with("openid.") && fields.insert(name, value).is_some() {
                return Err("Steam sign-in answer repeats a field".into());
            }
        }
        let field = |name: &str| fields.get(name).map(String::as_str).unwrap_or_default();
        let signed = field("openid.signed").split(',').collect::<HashSet<_>>();
        let steam_id = field("openid.claimed_id")
            .strip_prefix(OPENID_ID_PREFIX)
            .filter(|id| id.len() == 17 && id.bytes().all(|byte| byte.is_ascii_digit()))
            .ok_or("Steam sign-in names no player")?
            .to_string();
        // Only the game's own window listens on the loopback address; an answer
        // meant for another site must not open an account here.
        let for_the_game = reqwest::Url::parse(field("openid.return_to"))
            .is_ok_and(|url| url.scheme() == "http" && url.host_str() == Some("127.0.0.1"));
        if field("openid.mode") != "id_res"
            || field("openid.op_endpoint") != OPENID_ENDPOINT
            || field("openid.identity") != field("openid.claimed_id")
            || !for_the_game
            || !["op_endpoint", "claimed_id", "identity", "return_to", "response_nonce"]
                .iter()
                .all(|name| signed.contains(name))
        {
            return Err("Steam sign-in answer is not for this game".into());
        }
        fields.insert("openid.mode".into(), "check_authentication".into());
        let answer = self
            .http
            .post(&self.openid_endpoint)
            .form(&fields)
            .send()
            .await
            .map_err(|error| format!("Steam sign-in check failed: {error}"))?
            .text()
            .await
            .map_err(|error| format!("Steam sign-in check failed: {error}"))?;
        if !answer.lines().any(|line| line.trim() == "is_valid:true") {
            return Err("Steam did not confirm this sign-in".into());
        }
        Ok(steam_id)
    }

    async fn order(&self, order_id: &str) -> SteamResult<Order> {
        self.call("QueryTxn/v3", false, &[("orderid", order_id.to_string())])
            .await
            .map(|params| parse_order(&params))
    }

    /// The order as a purchase once Steam has charged it. `capture` charges an approved
    /// one; Steam asks for that only when the player comes back from its page.
    async fn settle(
        &self,
        steam_id: &str,
        order_id: &str,
        capture: bool,
    ) -> SteamResult<Option<JestPurchase>> {
        let mut order = self.order(order_id).await?;
        if order.steam_id != steam_id {
            return Err("order belongs to another player".into());
        }
        if capture && order.status == "Approved" {
            // A lost answer may still have charged the player: the order itself decides.
            if let Err(error) = self
                .call("FinalizeTxn/v2", true, &[("orderid", order_id.to_string())])
                .await
            {
                warn!("[store] steam order={order_id}: {error}");
            }
            order = self.order(order_id).await?;
        }
        Ok(self.purchase(&order))
    }

    fn purchase(&self, order: &Order) -> Option<JestPurchase> {
        (order.status == "Succeeded").then_some(JestPurchase {
            purchase_token: order.id.clone(),
            product_sku: order.product.clone()?,
            sandbox: Some(self.sandbox),
        })
    }
}

impl AppState {
    /// The player a Jest- or Steam-signed token names, with the config that signed it.
    pub(crate) fn verify_signed_player(
        &self,
        token: &str,
    ) -> SteamResult<(&JestConfig, JestPlayer)> {
        let now = sow_data::commerce::unix_now();
        let mut rejected = "signed players are not configured".to_string();
        for config in self
            .steam
            .as_ref()
            .map(|steam| &steam.signer)
            .into_iter()
            .chain(self.jest.as_ref())
        {
            match config.verify_player(token, now) {
                Ok(player) => return Ok((config, player)),
                Err(error) => rejected = error,
            }
        }
        Err(rejected)
    }
}

fn refuse(status: StatusCode, error: impl Into<String>) -> axum::response::Response {
    (status, Json(ErrorResponse { error: error.into() })).into_response()
}

fn configured(state: &AppState) -> Result<&SteamConfig, axum::response::Response> {
    state.steam.as_ref().ok_or_else(|| {
        refuse(StatusCode::SERVICE_UNAVAILABLE, "Steam purchases are not configured")
    })
}

fn signed_in<'a>(
    state: &'a AppState,
    headers: &HeaderMap,
) -> Result<(&'a SteamConfig, String), axum::response::Response> {
    let config = configured(state)?;
    let token = platform_auth_token(headers)
        .ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "sign in with Steam first"))?;
    config
        .signer
        .verify_player(&token, sow_data::commerce::unix_now())
        .map(|player| (config, player.player_id))
        .map_err(|error| refuse(StatusCode::UNAUTHORIZED, error))
}

/// GET /store/steam/products — the gem ladder with its price, only while Steam can charge.
pub(crate) async fn handle_products(
    State(state): State<Arc<AppState>>,
) -> axum::response::Response {
    if let Err(response) = configured(&state) {
        return response;
    }
    let products = sow_data::commerce::jest_gem_bundles()
        .into_iter()
        .map(|bundle| {
            serde_json::json!({
                "sku": bundle.product_id,
                "price": bundle.price_cents as f64 / 100.0,
                "currency": "USD",
            })
        })
        .collect::<Vec<_>>();
    Json(products).into_response()
}

#[derive(Deserialize)]
pub(crate) struct LoginRequest {
    /// Query string of the address Steam sent the player's browser back to.
    query: String,
}

/// POST /store/steam/login — trade Steam's sign-in answer for the player proof.
pub(crate) async fn handle_login(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<LoginRequest>,
) -> axum::response::Response {
    let config = match configured(&state) {
        Ok(config) => config,
        Err(response) => return response,
    };
    if let Err(response) = check_public_rate_limit(&state, &headers, "steam-login", 20) {
        return response;
    }
    let signed = match config.verify_login(&payload.query).await {
        Ok(steam_id) => config
            .signer
            .sign_player(&steam_id, sow_data::commerce::unix_now())
            .map(|signed| (steam_id, signed)),
        Err(error) => Err(error),
    };
    match signed {
        Ok((player_id, player_signed)) => Json(serde_json::json!({
            "player_id": player_id,
            "player_signed": player_signed,
        }))
        .into_response(),
        Err(error) => {
            warn!("[store] steam sign-in rejected: {error}");
            refuse(StatusCode::UNAUTHORIZED, error)
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct OrderRequest {
    product_id: String,
    #[serde(default)]
    language: String,
}

/// POST /store/steam/orders — open an order; the player approves it at `steam_url`.
pub(crate) async fn handle_order(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<OrderRequest>,
) -> axum::response::Response {
    let (config, steam_id) = match signed_in(&state, &headers) {
        Ok(signed_in) => signed_in,
        Err(response) => return response,
    };
    if let Err(response) = check_public_rate_limit(&state, &headers, "steam-order", 20) {
        return response;
    }
    let Some(bundle) = sow_data::commerce::jest_gem_bundles()
        .into_iter()
        .find(|bundle| bundle.product_id == payload.product_id)
    else {
        return refuse(StatusCode::BAD_REQUEST, "unknown product");
    };
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let order_id = ((millis << 22) | u64::from(rand::random::<u32>() >> 10)).to_string();
    let (language, description) = item_description(&payload.language, bundle.gems);
    let opened = config
        .call(
            "InitTxn/v3",
            true,
            &[
                ("orderid", order_id.clone()),
                ("steamid", steam_id),
                ("usersession", "web".into()),
                ("ipaddress", public_client_ip(&headers)),
                ("language", language.into()),
                ("currency", "USD".into()),
                ("itemcount", "1".into()),
                ("itemid[0]", bundle.gems.to_string()),
                ("qty[0]", "1".into()),
                ("amount[0]", bundle.price_cents.to_string()),
                ("description[0]", description),
            ],
        )
        .await;
    match opened.map(|params| text(&params["steamurl"])) {
        Ok(steam_url) if !steam_url.is_empty() => {
            info!("[store] steam order={order_id} sku={} opened", bundle.product_id);
            Json(serde_json::json!({ "order_id": order_id, "steam_url": steam_url }))
                .into_response()
        }
        Ok(_) => {
            error!("[store] steam order={order_id}: InitTxn returned no approval page");
            refuse(StatusCode::BAD_GATEWAY, "Steam returned no approval page")
        }
        Err(error) => {
            error!("[store] steam order={order_id} not opened: {error}");
            refuse(StatusCode::BAD_GATEWAY, "Steam did not open the order")
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct SettleRequest {
    order_ids: Vec<String>,
    /// True only when the player has just come back from Steam's approval page.
    #[serde(default)]
    capture: bool,
}

/// POST /store/steam/orders/settle — the paid orders among `order_ids`, signed for
/// `/store/jest/purchases`.
pub(crate) async fn handle_settle(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<SettleRequest>,
) -> axum::response::Response {
    let (config, steam_id) = match signed_in(&state, &headers) {
        Ok(signed_in) => signed_in,
        Err(response) => return response,
    };
    if let Err(response) = check_public_rate_limit(&state, &headers, "steam-settle", 30) {
        return response;
    }
    if payload.order_ids.len() > 10 || payload.order_ids.iter().any(|id| id.parse::<u64>().is_err())
    {
        return refuse(StatusCode::BAD_REQUEST, "invalid order");
    }
    let mut purchases = Vec::new();
    for order_id in &payload.order_ids {
        match config.settle(&steam_id, order_id, payload.capture).await {
            Ok(purchase) => purchases.extend(purchase),
            Err(error) => {
                error!("[store] steam order={order_id} not settled: {error}");
                return refuse(StatusCode::BAD_GATEWAY, "Steam did not answer for the order");
            }
        }
    }
    match config.signer.sign_purchases(&steam_id, &purchases) {
        Ok(purchases_signed) => Json(serde_json::json!({
            "purchases": purchases,
            "purchases_signed": purchases_signed,
        }))
        .into_response(),
        Err(error) => {
            error!("[store] {error}");
            refuse(StatusCode::INTERNAL_SERVER_ERROR, "purchase could not be signed")
        }
    }
}

/// Steam asks games to read its report at least daily: refunds and disputes arrive only there.
pub(crate) async fn settlement_worker(state: Arc<AppState>) {
    let Some(config) = state.steam.as_ref() else {
        return;
    };
    let mut since =
        rfc3339(sow_data::commerce::unix_now().saturating_sub(REPORT_LOOKBACK_SECS));
    loop {
        match read_report(&state, config, &since).await {
            Ok((next, more)) => {
                let advanced = next > since;
                since = since.max(next);
                if more && advanced {
                    continue;
                }
            }
            Err(error) => warn!("[store] steam report failed; retrying: {error}"),
        }
        tokio::time::sleep(REPORT_INTERVAL).await;
    }
}

/// Apply one report page; returns the latest update it lists and whether more may follow.
async fn read_report(
    state: &AppState,
    config: &SteamConfig,
    since: &str,
) -> Result<(String, bool), Box<dyn std::error::Error + Send + Sync>> {
    let params = config
        .call(
            "GetReport/v5",
            false,
            &[
                ("type", "SETTLEMENT".into()),
                ("time", since.to_string()),
                ("maxresults", REPORT_PAGE.to_string()),
            ],
        )
        .await?;
    let orders = params["orders"].as_array().cloned().unwrap_or_default();
    let mut latest = since.to_string();
    for order in orders.iter().map(parse_order) {
        apply_report_order(state, config, &order).await?;
        latest = latest.max(order.updated);
    }
    Ok((latest, orders.len() >= REPORT_PAGE))
}

async fn apply_report_order(
    state: &AppState,
    config: &SteamConfig,
    order: &Order,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (Some(sku), true) = (
        order.product.as_deref(),
        order.reversed() || order.status == "Succeeded",
    ) else {
        return Ok(());
    };
    let Some(account) = state
        .db
        .get_existing_identity("steam".to_string(), order.steam_id.clone())
        .await?
    else {
        warn!("[store] steam order={} is {} but its player has no account", order.id, order.status);
        return Ok(());
    };
    // The report repeats orders already applied; reading first avoids rewriting accounts.
    let record = state
        .db
        .purchase_record_for_account(&account.id, &format!("steam:{}", order.id))
        .await?;
    if order.reversed() {
        if record.is_none_or(|record| record.status != "revoked") {
            state
                .db
                .revoke_store_purchase(&account.id, "steam", &order.id, sku, config.sandbox)
                .await?;
            info!(
                "[store] steam order={} {} account={} sku={sku}: gems taken back",
                order.id,
                order.status,
                account_hint(Some(&account.id))
            );
        }
    } else if record.is_none() {
        state
            .db
            .grant_store_purchase(&account.id, "steam", &order.id, sku, config.sandbox)
            .await?;
        info!(
            "[store] steam order={} delivered from the report account={} sku={sku}",
            order.id,
            account_hint(Some(&account.id))
        );
    }
    Ok(())
}
