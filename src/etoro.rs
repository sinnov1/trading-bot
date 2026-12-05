//! Minimal client for eToro's public API, demo (virtual money) trading only.
//!
//! Docs: https://api-portal.etoro.com
//! The published docs disagree with themselves on some field names
//! (e.g. `positionId` vs `positionID`), so responses are parsed as
//! `serde_json::Value` and read with tolerant helpers.

use anyhow::{Context, Result, anyhow, bail};
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::{Value, json};
use uuid::Uuid;

const BASE_URL: &str = "https://public-api.etoro.com";

pub struct EtoroDemo {
    http: Client,
    api_key: String,
    user_key: String,
}

#[derive(Debug, Clone)]
pub struct Instrument {
    pub id: i64,
    pub symbol: String,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Rate {
    pub instrument_id: i64,
    pub bid: f64,
    pub ask: f64,
    pub date: String,
}

#[derive(Debug, Clone)]
pub struct Candle {
    pub from_date: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Debug, Clone)]
pub struct Position {
    pub position_id: i64,
    pub instrument_id: i64,
    pub is_buy: bool,
    pub amount: f64,
    pub units: f64,
    pub open_rate: f64,
    pub pnl: f64,
}

#[derive(Debug, Clone)]
pub struct Portfolio {
    pub credit: f64,
    pub unrealized_pnl: f64,
    pub positions: Vec<Position>,
    /// Orders accepted but not yet filled (e.g. placed while the market is closed).
    pub pending: Vec<PendingOrder>,
    /// The full response, for `portfolio --raw`.
    pub raw: Value,
}

#[derive(Debug, Clone)]
pub struct PendingOrder {
    /// Which list eToro reported it in, e.g. "ordersForOpen".
    pub kind: String,
    pub order_id: i64,
    pub instrument_id: i64,
    pub is_buy: bool,
    pub amount: f64,
    pub created: String,
}

#[derive(Debug, Clone)]
pub struct OrderReceipt {
    pub order_id: i64,
    pub reference_id: String,
}

/// Candle interval names as eToro spells them in the URL.
pub const INTERVALS: &[&str] = &[
    "OneMinute", "FiveMinutes", "TenMinutes", "FifteenMinutes", "ThirtyMinutes",
    "OneHour", "FourHours", "OneDay", "OneWeek",
];

impl EtoroDemo {
    pub fn new(api_key: String, user_key: String) -> Result<Self> {
        let http = Client::builder()
            .user_agent("trading-bot/0.1")
            .build()
            .context("building HTTP client")?;
        Ok(Self { http, api_key, user_key })
    }

    fn authed(&self, rb: RequestBuilder) -> RequestBuilder {
        rb.header("x-api-key", &self.api_key)
            .header("x-user-key", &self.user_key)
            .header("x-request-id", Uuid::new_v4().to_string())
    }

    fn send(&self, rb: RequestBuilder) -> Result<Value> {
        let resp = self.authed(rb).send().context("sending request to eToro")?;
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        if !status.is_success() {
            bail!("eToro API returned {status}: {text}");
        }
        serde_json::from_str(&text).with_context(|| format!("parsing eToro response: {text}"))
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.send(self.http.get(format!("{BASE_URL}{path}")))
    }

    /// Look up an instrument by exact ticker symbol, e.g. "AAPL".
    pub fn find_instrument(&self, symbol: &str) -> Result<Instrument> {
        let v = self.send(
            self.http
                .get(format!("{BASE_URL}/api/v2/market-data/instruments"))
                .query(&[("symbols", symbol)]),
        )?;
        let list = arr(&v, &["results", "items"]);
        let hit = list
            .iter()
            .find(|i| {
                str_field(i, &["symbol", "internalSymbolFull"])
                    .is_some_and(|s| s.eq_ignore_ascii_case(symbol))
            })
            .ok_or_else(|| anyhow!("no instrument with symbol {symbol}"))?;
        Ok(Instrument {
            id: int_field(hit, &["instrumentId", "instrumentID"])
                .ok_or_else(|| anyhow!("instrument without id: {hit}"))?,
            symbol: symbol.to_uppercase(),
            name: str_field(hit, &["displayName", "instrumentDisplayName"])
                .unwrap_or_default()
                .to_string(),
        })
    }

    /// Current bid/ask for up to 100 instruments.
    pub fn rates(&self, instrument_ids: &[i64]) -> Result<Vec<Rate>> {
        let ids = instrument_ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let v = self.send(
            self.http
                .get(format!("{BASE_URL}/api/v1/market-data/instruments/rates"))
                .query(&[("instrumentIds", ids)]),
        )?;
        Ok(arr(&v, &["rates"])
            .iter()
            .map(|r| Rate {
                instrument_id: int_field(r, &["instrumentID", "instrumentId"]).unwrap_or(0),
                bid: num_field(r, &["bid"]).unwrap_or(f64::NAN),
                ask: num_field(r, &["ask"]).unwrap_or(f64::NAN),
                date: str_field(r, &["date"]).unwrap_or_default().to_string(),
            })
            .collect())
    }

    /// Most recent `count` candles (max 1000), oldest first.
    pub fn candles(&self, instrument_id: i64, interval: &str, count: u32) -> Result<Vec<Candle>> {
        if !INTERVALS.contains(&interval) {
            bail!("unknown interval {interval}; use one of {INTERVALS:?}");
        }
        let count = count.clamp(1, 1000);
        let v = self.get(&format!(
            "/api/v1/market-data/instruments/{instrument_id}/history/candles/desc/{interval}/{count}"
        ))?;
        // Bars are nested: candles[0].candles[].
        let groups = arr(&v, &["candles"]);
        let bars = groups.first().map(|g| arr(g, &["candles"])).unwrap_or_default();
        let mut out: Vec<Candle> = bars
            .iter()
            .map(|c| Candle {
                from_date: str_field(c, &["fromDate"]).unwrap_or_default().to_string(),
                open: num_field(c, &["open"]).unwrap_or(f64::NAN),
                high: num_field(c, &["high"]).unwrap_or(f64::NAN),
                low: num_field(c, &["low"]).unwrap_or(f64::NAN),
                close: num_field(c, &["close"]).unwrap_or(f64::NAN),
                volume: num_field(c, &["volume"]).unwrap_or(0.0),
            })
            .collect();
        out.reverse();
        Ok(out)
    }

    /// Demo account cash, unrealized P&L and open positions.
    pub fn portfolio(&self) -> Result<Portfolio> {
        let v = self.get("/api/v1/trading/info/demo/pnl")?;
        let p = v.get("clientPortfolio").unwrap_or(&v);
        let positions = arr(p, &["positions"])
            .iter()
            .map(|pos| Position {
                position_id: int_field(pos, &["positionID", "positionId"]).unwrap_or(0),
                instrument_id: int_field(pos, &["instrumentID", "instrumentId"]).unwrap_or(0),
                is_buy: pos.get("isBuy").and_then(Value::as_bool).unwrap_or(true),
                amount: num_field(pos, &["amount"]).unwrap_or(0.0),
                units: num_field(pos, &["units"]).unwrap_or(0.0),
                open_rate: num_field(pos, &["openRate"]).unwrap_or(f64::NAN),
                pnl: pos
                    .get("unrealizedPnL")
                    .and_then(|u| num_field(u, &["pnL", "pnl"]))
                    .unwrap_or(0.0),
            })
            .collect();
        let mut pending = Vec::new();
        for kind in ["ordersForOpen", "orders", "entryOrders", "stockOrders"] {
            for o in arr(p, &[kind]) {
                pending.push(PendingOrder {
                    kind: kind.to_string(),
                    order_id: int_field(&o, &["orderID", "orderId"]).unwrap_or(0),
                    instrument_id: int_field(&o, &["instrumentID", "instrumentId"]).unwrap_or(0),
                    is_buy: o.get("isBuy").and_then(Value::as_bool).unwrap_or(true),
                    amount: num_field(&o, &["amount", "amountInDollars"]).unwrap_or(0.0),
                    created: str_field(&o, &["openDateTime", "lastUpdate", "requestOccurred"])
                        .unwrap_or_default()
                        .to_string(),
                });
            }
        }
        Ok(Portfolio {
            credit: num_field(p, &["credit"]).unwrap_or(0.0),
            unrealized_pnl: num_field(p, &["unrealizedPnL"]).unwrap_or(0.0),
            positions,
            pending,
            raw: v.clone(),
        })
    }

    /// Open a demo market buy for `amount_usd` dollars, no leverage.
    /// A success only means eToro accepted the order, not that it filled.
    pub fn buy(&self, instrument_id: i64, amount_usd: f64) -> Result<OrderReceipt> {
        if amount_usd.is_nan() || amount_usd <= 0.0 {
            bail!("amount must be positive");
        }
        let body = json!({
            "action": "open",
            "transaction": "buy",
            "instrumentId": instrument_id,
            "orderType": "mkt",
            "amount": amount_usd,
            "orderCurrency": "usd",
            "leverage": 1,
            "stopLossType": "fixed",
        });
        let v = self.send(
            self.http
                .post(format!("{BASE_URL}/api/v2/trading/execution/demo/orders"))
                .json(&body),
        )?;
        Ok(OrderReceipt {
            order_id: int_field(&v, &["orderId", "orderID"]).unwrap_or(0),
            reference_id: str_field(&v, &["referenceId"]).unwrap_or_default().to_string(),
        })
    }

    /// Close a whole demo position at market.
    pub fn close(&self, position_id: i64, instrument_id: i64) -> Result<i64> {
        let body = json!({ "InstrumentID": instrument_id, "UnitsToDeduct": null });
        let v = self.send(
            self.http
                .post(format!(
                    "{BASE_URL}/api/v1/trading/execution/demo/market-close-orders/positions/{position_id}"
                ))
                .json(&body),
        )?;
        Ok(v.get("orderForClose")
            .and_then(|o| int_field(o, &["orderID", "orderId"]))
            .unwrap_or(0))
    }
}

// ---- tolerant JSON helpers -------------------------------------------------

fn first<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| v.get(*k)).filter(|x| !x.is_null())
}

fn arr(v: &Value, keys: &[&str]) -> Vec<Value> {
    first(v, keys).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn str_field<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    first(v, keys).and_then(Value::as_str)
}

fn num_field(v: &Value, keys: &[&str]) -> Option<f64> {
    first(v, keys).and_then(|x| x.as_f64().or_else(|| x.as_str()?.parse().ok()))
}

fn int_field(v: &Value, keys: &[&str]) -> Option<i64> {
    first(v, keys).and_then(|x| x.as_i64().or_else(|| x.as_str()?.parse().ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers_accept_either_casing() {
        let v = json!({"positionId": 7, "instrumentID": "42", "bid": "1.5"});
        assert_eq!(int_field(&v, &["positionID", "positionId"]), Some(7));
        assert_eq!(int_field(&v, &["instrumentId", "instrumentID"]), Some(42));
        assert_eq!(num_field(&v, &["bid"]), Some(1.5));
        assert_eq!(arr(&v, &["missing"]).len(), 0);
    }
}
