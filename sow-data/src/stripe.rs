//! Gem purchases on the website through Stripe Checkout. The player pays on Stripe's
//! page; the signed webhook is the only thing that delivers gems or takes them back.
//! Prices come from `commerce::GEM_BUNDLES`; nothing is configured in Stripe's catalog.

use super::*;

type StripeResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const SIGNATURE_TOLERANCE_SECS: u64 = 5 * 60;

pub struct StripeConfig {
    secret_key: String,
    webhook_secret: String,
    api_origin: String,
    http: reqwest::Client,
}

fn field<'a>(value: &'a serde_json::Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

impl StripeConfig {
    /// `SOW_STRIPE_SECRET_KEY` + `SOW_STRIPE_WEBHOOK_SECRET`; `None` when Stripe is not
    /// configured. `SOW_STRIPE_API_ORIGIN` points at a stand-in.
    pub fn from_env() -> Option<Result<Self, String>> {
        let var = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let (secret_key, webhook_secret) =
            match (var("SOW_STRIPE_SECRET_KEY"), var("SOW_STRIPE_WEBHOOK_SECRET")) {
                (Some(secret_key), Some(webhook_secret)) => (secret_key, webhook_secret),
                (None, None) => return None,
                _ => {
                    return Some(Err(
                        "set both SOW_STRIPE_SECRET_KEY and SOW_STRIPE_WEBHOOK_SECRET, or neither"
                            .into(),
                    ));
                }
            };
        let http = match reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(20))
            .build()
        {
            Ok(http) => http,
            Err(error) => return Some(Err(error.to_string())),
        };
        Some(Ok(Self {
            secret_key,
            webhook_secret,
            api_origin: var("SOW_STRIPE_API_ORIGIN")
                .unwrap_or_else(|| "https://api.stripe.com".into()),
            http,
        }))
    }

    async fn send(&self, request: reqwest::RequestBuilder) -> StripeResult<serde_json::Value> {
        let response = request.bearer_auth(&self.secret_key).send().await?;
        let status = response.status();
        let body = response.json::<serde_json::Value>().await?;
        if !status.is_success() {
            return Err(format!("HTTP {status}: {}", field(&body["error"], "message")).into());
        }
        Ok(body)
    }

    /// `Stripe-Signature: t=<unix>,v1=<hex hmac of "t.body">[,v1=…]`
    fn signed_by_stripe(&self, header: &str, body: &[u8], now: u64) -> bool {
        let parts = || header.split(',').filter_map(|part| part.trim().split_once('='));
        let Some(timestamp) = parts().find(|(name, _)| *name == "t").map(|(_, value)| value) else {
            return false;
        };
        if !timestamp
            .parse::<u64>()
            .is_ok_and(|sent| sent.abs_diff(now) <= SIGNATURE_TOLERANCE_SECS)
        {
            return false;
        }
        let mut mac =
            <hmac::Hmac<sha2::Sha256> as hmac::Mac>::new_from_slice(self.webhook_secret.as_bytes())
                .expect("HMAC accepts every key length");
        mac.update(timestamp.as_bytes());
        mac.update(b".");
        mac.update(body);
        parts()
            .filter(|(name, _)| *name == "v1")
            .filter_map(|(_, value)| hex::decode(value).ok())
            .any(|signature| mac.clone().verify_slice(&signature).is_ok())
    }
}

fn refuse(status: StatusCode, error: &str) -> axum::response::Response {
    (status, Json(ErrorResponse { error: error.to_string() })).into_response()
}

/// The site the player is on, so Stripe sends them back to it.
fn game_origin(headers: &HeaderMap) -> Option<String> {
    let origin = headers.get(header::ORIGIN)?.to_str().ok()?;
    let url = reqwest::Url::parse(origin).ok()?;
    let host = url.host_str()?;
    let ours = url.scheme() == "https"
        && (host == "shacklesofwar.com" || host.ends_with(".shacklesofwar.com"));
    let local = url.scheme() == "http" && matches!(host, "localhost" | "127.0.0.1");
    (ours || local).then(|| url.origin().ascii_serialization())
}

#[derive(Deserialize)]
pub(crate) struct CheckoutRequest {
    account_id: String,
    #[serde(default)]
    auth_secret: Option<String>,
    product_id: String,
    #[serde(default)]
    language: String,
}

/// POST /store/stripe/checkout — open Stripe's payment page for one gem pack.
pub(crate) async fn handle_checkout(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(payload): Json<CheckoutRequest>,
) -> axum::response::Response {
    let Some(config) = state.stripe.as_ref() else {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, "Stripe purchases are not configured");
    };
    if let Err(response) = check_public_rate_limit(&state, &headers, "stripe-checkout", 20) {
        return response;
    }
    let Some(origin) = game_origin(&headers) else {
        return refuse(StatusCode::FORBIDDEN, "gem packs are sold on the game's own site");
    };
    let Some(bundle) = sow_data::commerce::gem_bundle(&payload.product_id) else {
        return refuse(StatusCode::BAD_REQUEST, "unknown product");
    };
    let account_id = match store_account_for_request(
        &state,
        &headers,
        &payload.account_id,
        payload.auth_secret.as_deref(),
    )
    .await
    {
        Ok(account_id) => account_id,
        Err(response) => return response.into_response(),
    };
    let (_, name) = steam::item_description(&payload.language, bundle.gems);
    let amount = bundle.price_cents.to_string();
    let success_url = format!("{origin}/play/?checkout=success");
    let cancel_url = format!("{origin}/play/?checkout=cancel");
    let form = [
        ("mode", "payment"),
        ("success_url", &success_url),
        ("cancel_url", &cancel_url),
        ("line_items[0][quantity]", "1"),
        ("line_items[0][price_data][currency]", "usd"),
        ("line_items[0][price_data][unit_amount]", &amount),
        ("line_items[0][price_data][product_data][name]", &name),
        // Refunds and disputes name only the payment, so it carries the order too.
        ("payment_intent_data[metadata][sow_account]", &account_id),
        ("payment_intent_data[metadata][sow_product]", &bundle.product_id),
        ("metadata[sow_account]", &account_id),
        ("metadata[sow_product]", &bundle.product_id),
    ];
    let opened = config
        .send(
            config
                .http
                .post(format!("{}/v1/checkout/sessions", config.api_origin))
                .form(&form),
        )
        .await;
    match opened {
        Ok(session) if !field(&session, "url").is_empty() => {
            info!(
                "[store] stripe checkout opened account={} sku={}",
                account_hint(Some(&account_id)),
                bundle.product_id
            );
            Json(serde_json::json!({ "url": session["url"] })).into_response()
        }
        Ok(_) => {
            error!("[store] stripe checkout returned no payment page");
            refuse(StatusCode::BAD_GATEWAY, "Stripe returned no payment page")
        }
        Err(error) => {
            error!("[store] stripe checkout not opened: {error}");
            refuse(StatusCode::BAD_GATEWAY, "Stripe did not open the payment")
        }
    }
}

/// POST /internal/stripe/webhook — the one route Stripe may call. An error answer makes
/// Stripe send the event again; delivery is once per payment.
pub(crate) async fn handle_webhook(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    let Some(config) = state.stripe.as_ref() else {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, "Stripe purchases are not configured");
    };
    let signature = headers
        .get("stripe-signature")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !config.signed_by_stripe(signature, &body, sow_data::commerce::unix_now()) {
        warn!("[store] stripe webhook with an invalid signature");
        return refuse(StatusCode::UNAUTHORIZED, "invalid signature");
    }
    let Ok(event) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return refuse(StatusCode::BAD_REQUEST, "invalid event");
    };
    match apply_event(&state, config, &event).await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(error) => {
            error!("[store] stripe event={} not applied: {error}", field(&event, "id"));
            refuse(StatusCode::SERVICE_UNAVAILABLE, "event not applied")
        }
    }
}

async fn apply_event(
    state: &AppState,
    config: &StripeConfig,
    event: &serde_json::Value,
) -> StripeResult<()> {
    let object = &event["data"]["object"];
    let payment = field(object, "payment_intent");
    let reversed = match field(event, "type") {
        "checkout.session.completed" | "checkout.session.async_payment_succeeded" => false,
        "charge.refunded" | "charge.dispute.created" => true,
        _ => return Ok(()),
    };
    // Some methods confirm later, and a partial refund keeps the pack.
    if payment.is_empty()
        || (!reversed && field(object, "payment_status") != "paid")
        || (field(object, "object") == "charge" && object["refunded"] != true)
    {
        return Ok(());
    }
    let fetched;
    let metadata = if reversed {
        fetched = config
            .send(
                config
                    .http
                    .get(format!("{}/v1/payment_intents/{payment}", config.api_origin)),
            )
            .await?;
        &fetched["metadata"]
    } else {
        &object["metadata"]
    };
    let (account_id, sku) = (field(metadata, "sow_account"), field(metadata, "sow_product"));
    if account_id.is_empty() || sku.is_empty() {
        // The Stripe account may charge for other things.
        return Ok(());
    }
    let sandbox = event["livemode"] != true;
    let changed = if reversed {
        state.db.revoke_store_purchase(account_id, "stripe", payment, sku, sandbox).await?
    } else {
        state.db.grant_store_purchase(account_id, "stripe", payment, sku, sandbox).await?.1
    };
    info!(
        "[store] stripe {} account={} sku={sku} changed={changed} sandbox={sandbox}",
        field(event, "type"),
        account_hint(Some(account_id))
    );
    Ok(())
}
