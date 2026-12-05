//! Moving-average crossover strategy and a simple daily backtester.
//!
//! Rule: be fully invested in a stock while its fast moving average of
//! closing prices is above its slow one, otherwise hold cash. The signal is
//! computed from a day's close and traded at the next day's open, so the
//! backtest never uses prices it could not have known.

use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct Bar {
    pub date: String,
    pub open: f64,
    pub close: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct Params {
    pub fast: usize,
    pub slow: usize,
    /// Flat fee in USD charged on every buy and every sell.
    pub fee_per_trade: f64,
    /// Starting cash for this stock.
    pub capital: f64,
}

#[derive(Debug, Clone)]
pub struct Stats {
    pub total_return: f64,
    pub cagr: f64,
    pub max_drawdown: f64,
    pub sharpe: f64,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub capital: f64,
    pub start: String,
    pub end: String,
    pub trades: usize,
    pub fees: f64,
    /// Share of days spent invested.
    pub exposure: f64,
    pub strategy: Stats,
    pub buy_and_hold: Stats,
    /// (date, strategy equity, buy-and-hold equity)
    pub equity: Vec<(String, f64, f64)>,
}

/// Simple moving average; `None` until `n` values are available.
pub fn sma(values: &[f64], n: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; values.len()];
    if n == 0 {
        return out;
    }
    let mut sum = 0.0;
    for (i, v) in values.iter().enumerate() {
        sum += v;
        if i >= n {
            sum -= values[i - n];
        }
        if i + 1 >= n {
            out[i] = Some(sum / n as f64);
        }
    }
    out
}

/// For each day, whether the strategy wants to be invested after that close.
/// `None` while the slow average is still warming up.
pub fn signals(closes: &[f64], fast: usize, slow: usize) -> Vec<Option<bool>> {
    let f = sma(closes, fast);
    let s = sma(closes, slow);
    f.iter()
        .zip(&s)
        .map(|(f, s)| Some(f.as_ref()? > s.as_ref()?))
        .collect()
}

pub fn run(bars: &[Bar], p: Params) -> Option<Report> {
    if p.fast == 0 || p.fast >= p.slow {
        return None;
    }
    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let sig = signals(&closes, p.fast, p.slow);
    // First day we may act: the day after the first valid signal.
    let first = sig.iter().position(Option::is_some)? + 1;
    if first >= bars.len() {
        return None;
    }

    let mut cash = p.capital;
    let mut units = 0.0;
    let mut trades = 0;
    let mut fees = 0.0;
    let mut invested_days = 0;
    let bh_units = (p.capital - p.fee_per_trade) / bars[first].open;
    let mut equity = Vec::with_capacity(bars.len() - first);

    for i in first..bars.len() {
        let want = sig[i - 1].unwrap_or(false);
        let px = bars[i].open;
        if want && units == 0.0 && cash > p.fee_per_trade {
            cash -= p.fee_per_trade;
            units = cash / px;
            cash = 0.0;
            trades += 1;
            fees += p.fee_per_trade;
        } else if !want && units > 0.0 {
            cash += units * px - p.fee_per_trade;
            units = 0.0;
            trades += 1;
            fees += p.fee_per_trade;
        }
        if units > 0.0 {
            invested_days += 1;
        }
        equity.push((
            bars[i].date.clone(),
            cash + units * bars[i].close,
            bh_units * bars[i].close,
        ));
    }

    let strat: Vec<f64> = equity.iter().map(|e| e.1).collect();
    let bh: Vec<f64> = equity.iter().map(|e| e.2).collect();
    Some(Report {
        capital: p.capital,
        start: bars[first].date.clone(),
        end: bars.last()?.date.clone(),
        trades,
        fees,
        exposure: invested_days as f64 / equity.len() as f64,
        strategy: stats(&strat, p.capital),
        buy_and_hold: stats(&bh, p.capital),
        equity,
    })
}

impl Report {
    pub fn strategy_start_capital(&self) -> f64 {
        self.capital
    }
}

/// Combine several per-stock equity curves on the dates they all share.
pub fn combine(reports: &[Report]) -> Vec<(String, f64, f64)> {
    let mut by_date: BTreeMap<&str, (f64, f64, usize)> = BTreeMap::new();
    for r in reports {
        for (d, s, b) in &r.equity {
            let e = by_date.entry(d.as_str()).or_default();
            e.0 += s;
            e.1 += b;
            e.2 += 1;
        }
    }
    by_date
        .into_iter()
        .filter(|(_, v)| v.2 == reports.len())
        .map(|(d, v)| (d.to_string(), v.0, v.1))
        .collect()
}

pub fn stats(equity: &[f64], start: f64) -> Stats {
    let end = *equity.last().unwrap_or(&start);
    let years = equity.len() as f64 / 252.0;
    let total_return = end / start - 1.0;
    let cagr = if years > 0.0 && end > 0.0 {
        (end / start).powf(1.0 / years) - 1.0
    } else {
        0.0
    };
    let mut peak = start;
    let mut max_drawdown = 0.0_f64;
    for &e in equity {
        peak = peak.max(e);
        max_drawdown = max_drawdown.max(1.0 - e / peak);
    }
    let rets: Vec<f64> = std::iter::once(start)
        .chain(equity.iter().copied())
        .collect::<Vec<_>>()
        .windows(2)
        .map(|w| w[1] / w[0] - 1.0)
        .collect();
    let n = rets.len() as f64;
    let mean = rets.iter().sum::<f64>() / n.max(1.0);
    let var = rets.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0);
    let sharpe = if var > 0.0 { mean / var.sqrt() * 252f64.sqrt() } else { 0.0 };
    Stats { total_return, cagr, max_drawdown, sharpe }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(closes: &[f64]) -> Vec<Bar> {
        closes
            .iter()
            .enumerate()
            .map(|(i, &c)| Bar { date: format!("d{i:04}"), open: c, close: c })
            .collect()
    }

    #[test]
    fn sma_matches_hand_calculation() {
        let s = sma(&[1.0, 2.0, 3.0, 4.0], 2);
        assert_eq!(s, vec![None, Some(1.5), Some(2.5), Some(3.5)]);
    }

    #[test]
    fn rising_market_buys_once_and_stays_invested() {
        let closes: Vec<f64> = (1..=100).map(f64::from).collect();
        let p = Params { fast: 3, slow: 10, fee_per_trade: 1.0, capital: 1000.0 };
        let r = run(&bars(&closes), p).unwrap();
        assert_eq!(r.trades, 1);
        assert_eq!(r.fees, 1.0);
        assert!(r.exposure > 0.99);
        assert!(r.strategy.total_return > 5.0);
        assert!(r.strategy.max_drawdown < 0.01, "only the entry fee");
    }

    #[test]
    fn falling_market_stays_in_cash() {
        let closes: Vec<f64> = (1..=100).rev().map(f64::from).collect();
        let p = Params { fast: 3, slow: 10, fee_per_trade: 1.0, capital: 1000.0 };
        let r = run(&bars(&closes), p).unwrap();
        assert_eq!(r.trades, 0);
        assert_eq!(r.strategy.total_return, 0.0);
        assert!(r.buy_and_hold.total_return < -0.8);
    }

    #[test]
    fn signal_is_traded_next_day_not_same_day() {
        // Flat, then one jump. The jump day's close turns the signal on,
        // so the buy happens at the following open, after the jump.
        let mut closes = vec![10.0; 20];
        closes.push(20.0);
        closes.push(20.0);
        let p = Params { fast: 2, slow: 5, fee_per_trade: 0.0, capital: 100.0 };
        let r = run(&bars(&closes), p).unwrap();
        assert_eq!(r.trades, 1);
        assert!(r.strategy.total_return.abs() < 1e-9, "no profit from the jump itself");
    }

    #[test]
    fn rejects_bad_params() {
        let b = bars(&[1.0; 50]);
        let p = Params { fast: 10, slow: 10, fee_per_trade: 0.0, capital: 1.0 };
        assert!(run(&b, p).is_none());
    }
}
