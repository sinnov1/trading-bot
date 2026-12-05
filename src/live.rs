//! Daily run on the eToro demo account: compute each stock's signal from
//! daily closes, compare with what the account holds, and buy or close.
//!
//! Run it once a day after the US close (22:00 Oslo time or later). Orders
//! placed then wait as pending and fill at the next open, which is exactly
//! what the backtest assumes.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use anyhow::Result;

use crate::backtest::signals;
use crate::etoro::{EtoroDemo, Portfolio};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Total USD the bot may have invested across all stocks.
    pub budget: f64,
    /// Max USD in any one stock.
    pub max_position: f64,
    /// Max orders (buys plus closes) in one run.
    pub max_orders: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Buy { amount: f64 },
    Close { position_ids: Vec<i64> },
    Hold,
    Skip(String),
}

#[derive(Debug, Clone)]
pub struct Decision {
    pub symbol: String,
    pub last_close: f64,
    pub fast_sma: f64,
    pub slow_sma: f64,
    pub want_long: Option<bool>,
    pub held: bool,
    pub action: Action,
}

/// What to do for one stock. Pure, so it can be unit tested.
pub fn decide(
    want_long: Option<bool>,
    held_position_ids: &[i64],
    has_pending_order: bool,
    target_amount: f64,
    cash_available: f64,
) -> Action {
    let held = !held_position_ids.is_empty();
    match want_long {
        None => Action::Skip("not enough price history".into()),
        _ if has_pending_order => Action::Skip("an order is already pending".into()),
        Some(true) if held => Action::Hold,
        Some(true) if target_amount < 10.0 => Action::Skip("budget used up".into()),
        Some(true) if cash_available < target_amount => {
            Action::Skip(format!("only ${cash_available:.2} cash available"))
        }
        Some(true) => Action::Buy { amount: target_amount },
        Some(false) if held => Action::Close { position_ids: held_position_ids.to_vec() },
        Some(false) => Action::Hold,
    }
}

fn invested_in_bot_stocks(p: &Portfolio, ids: &[i64]) -> f64 {
    p.positions
        .iter()
        .filter(|x| ids.contains(&x.instrument_id))
        .map(|x| x.amount)
        .sum::<f64>()
        + p.pending
            .iter()
            .filter(|o| ids.contains(&o.instrument_id) && o.is_buy)
            .map(|o| o.amount)
            .sum::<f64>()
}

pub struct RunConfig<'a> {
    pub symbols: &'a [String],
    pub fast: usize,
    pub slow: usize,
    pub limits: Limits,
    pub dry_run: bool,
    pub log_path: &'a Path,
}

pub fn run(api: &EtoroDemo, cfg: &RunConfig) -> Result<Vec<Decision>> {
    let RunConfig { symbols, fast, slow, limits, dry_run, log_path } = *cfg;
    anyhow::ensure!(fast > 0 && fast < slow, "--fast must be smaller than --slow");
    let portfolio = api.portfolio()?;

    let instruments = symbols
        .iter()
        .map(|s| api.find_instrument(s))
        .collect::<Result<Vec<_>>>()?;
    let ids: Vec<i64> = instruments.iter().map(|i| i.id).collect();

    let per_stock = (limits.budget / symbols.len() as f64).min(limits.max_position);
    let mut invested = invested_in_bot_stocks(&portfolio, &ids);
    let mut cash = portfolio.credit;
    let mut orders = 0;
    let mut out = Vec::new();

    for inst in &instruments {
        let candles = api.candles(inst.id, "OneDay", (slow + 5) as u32)?;
        let closes: Vec<f64> = candles.iter().map(|c| c.close).filter(|c| c.is_finite()).collect();
        let sig = signals(&closes, fast, slow);
        let want_long = sig.last().copied().flatten();
        let sma = |n: usize| {
            closes.len().checked_sub(n).map_or(f64::NAN, |s| closes[s..].iter().sum::<f64>() / n as f64)
        };

        let held: Vec<i64> = portfolio
            .positions
            .iter()
            .filter(|p| p.instrument_id == inst.id && p.is_buy)
            .map(|p| p.position_id)
            .collect();
        let pending = portfolio.pending.iter().any(|o| o.instrument_id == inst.id);
        let room = (limits.budget - invested).max(0.0);
        let target = per_stock.min(room);

        let mut action = decide(want_long, &held, pending, target, cash);
        if matches!(action, Action::Buy { .. } | Action::Close { .. }) && orders >= limits.max_orders {
            action = Action::Skip(format!("max {} orders per run reached", limits.max_orders));
        }

        let mut note = String::new();
        if !dry_run {
            match &action {
                Action::Buy { amount } => match api.buy(inst.id, *amount) {
                    Ok(r) => {
                        note = format!("order {}", r.order_id);
                        cash -= amount;
                        invested += amount;
                    }
                    Err(e) => note = format!("buy failed: {e}"),
                },
                Action::Close { position_ids } => {
                    for pid in position_ids {
                        match api.close(*pid, inst.id) {
                            Ok(o) => note.push_str(&format!("close order {o}; ")),
                            Err(e) => note.push_str(&format!("close {pid} failed: {e}; ")),
                        }
                    }
                }
                _ => {}
            }
        }
        if matches!(action, Action::Buy { .. } | Action::Close { .. }) {
            orders += 1;
        }

        let d = Decision {
            symbol: inst.symbol.clone(),
            last_close: closes.last().copied().unwrap_or(f64::NAN),
            fast_sma: sma(fast),
            slow_sma: sma(slow),
            want_long,
            held: !held.is_empty(),
            action,
        };
        log(log_path, &d, dry_run, &note, candles.last().map(|c| c.from_date.as_str()))?;
        print(&d, dry_run, &note);
        out.push(d);
    }
    Ok(out)
}

fn action_text(a: &Action) -> String {
    match a {
        Action::Buy { amount } => format!("BUY ${amount:.2}"),
        Action::Close { position_ids } => format!("CLOSE {} position(s)", position_ids.len()),
        Action::Hold => "hold".into(),
        Action::Skip(why) => format!("skip ({why})"),
    }
}

fn print(d: &Decision, dry_run: bool, note: &str) {
    let signal = match d.want_long {
        Some(true) => "long",
        Some(false) => "cash",
        None => "n/a",
    };
    println!(
        "{:<6} close {:>9.2}  fast {:>9.2}  slow {:>9.2}  signal {:<4}  held {:<3}  -> {}{}{}",
        d.symbol,
        d.last_close,
        d.fast_sma,
        d.slow_sma,
        signal,
        if d.held { "yes" } else { "no" },
        action_text(&d.action),
        if dry_run { " [dry run]" } else { "" },
        if note.is_empty() { String::new() } else { format!("  {note}") },
    );
}

fn log(path: &Path, d: &Decision, dry_run: bool, note: &str, candle_date: Option<&str>) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = !path.exists();
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    if new {
        writeln!(f, "run_at_unix,candle_date,symbol,close,fast_sma,slow_sma,signal,held,action,dry_run,note")?;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    writeln!(
        f,
        "{now},{},{},{:.4},{:.4},{:.4},{},{},\"{}\",{dry_run},\"{}\"",
        candle_date.unwrap_or(""),
        d.symbol,
        d.last_close,
        d.fast_sma,
        d.slow_sma,
        d.want_long.map_or("", |w| if w { "long" } else { "cash" }),
        d.held,
        action_text(&d.action).replace('"', "'"),
        note.replace('"', "'"),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buys_when_signal_on_and_not_held() {
        assert_eq!(decide(Some(true), &[], false, 1000.0, 5000.0), Action::Buy { amount: 1000.0 });
    }

    #[test]
    fn holds_when_already_in() {
        assert_eq!(decide(Some(true), &[7], false, 1000.0, 5000.0), Action::Hold);
    }

    #[test]
    fn closes_all_positions_when_signal_off() {
        assert_eq!(
            decide(Some(false), &[7, 8], false, 1000.0, 5000.0),
            Action::Close { position_ids: vec![7, 8] }
        );
    }

    #[test]
    fn never_doubles_up_while_an_order_is_pending() {
        assert!(matches!(decide(Some(true), &[], true, 1000.0, 5000.0), Action::Skip(_)));
    }

    #[test]
    fn respects_cash_and_budget() {
        assert!(matches!(decide(Some(true), &[], false, 1000.0, 500.0), Action::Skip(_)));
        assert!(matches!(decide(Some(true), &[], false, 0.0, 5000.0), Action::Skip(_)));
    }

    #[test]
    fn no_signal_does_nothing() {
        assert!(matches!(decide(None, &[1], false, 1000.0, 5000.0), Action::Skip(_)));
    }
}
