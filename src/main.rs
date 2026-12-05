mod backtest;
mod etoro;
mod live;

use anyhow::Result;
use clap::{Parser, Subcommand};
use etoro::EtoroDemo;

/// Paper-trading bot for US stocks, using eToro's demo (virtual money) account.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// eToro public API key (Settings > Trading > API keys on etoro.com).
    #[arg(long, env = "ETORO_API_KEY", hide_env_values = true)]
    api_key: String,
    /// eToro user key for the demo portfolio.
    #[arg(long, env = "ETORO_USER_KEY", hide_env_values = true)]
    user_key: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show demo cash, P&L, open positions and pending orders.
    Portfolio {
        /// Print eToro's full JSON response instead of the summary.
        #[arg(long)]
        raw: bool,
    },
    /// Show the current bid/ask for one or more tickers, e.g. `quote AAPL MSFT`.
    Quote { symbols: Vec<String> },
    /// Show recent price candles for a ticker.
    Candles {
        symbol: String,
        #[arg(long, default_value = "OneDay")]
        interval: String,
        #[arg(long, default_value_t = 20)]
        count: u32,
    },
    /// Buy a ticker for a dollar amount on the DEMO account.
    Buy { symbol: String, amount_usd: f64 },
    /// Close an open DEMO position by its position id (see `portfolio`).
    Close { position_id: i64 },
    /// Backtest the moving-average crossover strategy on daily prices
    /// (up to ~4 years, eToro's 1000-candle limit). Places no orders.
    Backtest {
        /// Tickers; capital is split equally between them.
        #[arg(required = true)]
        symbols: Vec<String>,
        /// Fast moving average, in trading days.
        #[arg(long, default_value_t = 50)]
        fast: usize,
        /// Slow moving average, in trading days.
        #[arg(long, default_value_t = 200)]
        slow: usize,
        /// Total starting capital in USD.
        #[arg(long, default_value_t = 10_000.0)]
        capital: f64,
        /// Fee in USD per buy or sell (eToro showed $1 on a $100 demo order).
        #[arg(long, default_value_t = 1.0)]
        fee: f64,
        /// Number of daily candles to fetch (max 1000).
        #[arg(long, default_value_t = 1000)]
        days: u32,
        /// Write the combined daily equity curve to this CSV file.
        #[arg(long)]
        csv: Option<std::path::PathBuf>,
    },
    /// Daily run on the DEMO account: check each stock's signal and buy or
    /// close. Run once a day after the US market closes.
    Run {
        /// Tickers the bot trades.
        #[arg(default_values_t = ["AAPL", "MSFT", "NVDA", "GOOGL", "AMZN"].map(String::from))]
        symbols: Vec<String>,
        #[arg(long, default_value_t = 50)]
        fast: usize,
        #[arg(long, default_value_t = 200)]
        slow: usize,
        /// Total USD the bot may have invested at once.
        #[arg(long, default_value_t = 10_000.0)]
        budget: f64,
        /// Max USD in any one stock.
        #[arg(long, default_value_t = 2_500.0)]
        max_position: f64,
        /// Max orders (buys plus closes) per run.
        #[arg(long, default_value_t = 5)]
        max_orders: usize,
        /// Show what it would do without placing orders.
        #[arg(long)]
        dry_run: bool,
        /// CSV file every decision is appended to.
        #[arg(long, default_value = "logs/decisions.csv")]
        log: std::path::PathBuf,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let api = EtoroDemo::new(cli.api_key, cli.user_key)?;

    match cli.command {
        Command::Portfolio { raw } => {
            let p = api.portfolio()?;
            if raw {
                println!("{}", serde_json::to_string_pretty(&p.raw)?);
                return Ok(());
            }
            println!("Cash (credit):   ${:.2}", p.credit);
            println!("Unrealized P&L:  ${:.2}", p.unrealized_pnl);
            println!("Open positions:  {}", p.positions.len());
            for pos in &p.positions {
                println!(
                    "  #{:<12} instrument {:<6} {} ${:>9.2}  {:>10.4} units @ {:>9.2}  P&L ${:.2}",
                    pos.position_id,
                    pos.instrument_id,
                    if pos.is_buy { "BUY " } else { "SELL" },
                    pos.amount,
                    pos.units,
                    pos.open_rate,
                    pos.pnl
                );
            }
            println!("Pending orders:  {}", p.pending.len());
            for o in &p.pending {
                println!(
                    "  order {:<12} instrument {:<6} {} ${:>9.2}  {} ({})",
                    o.order_id,
                    o.instrument_id,
                    if o.is_buy { "BUY " } else { "SELL" },
                    o.amount,
                    o.created,
                    o.kind
                );
            }
        }
        Command::Quote { symbols } => {
            let instruments = symbols
                .iter()
                .map(|s| api.find_instrument(s))
                .collect::<Result<Vec<_>>>()?;
            let ids: Vec<i64> = instruments.iter().map(|i| i.id).collect();
            for r in api.rates(&ids)? {
                let sym = instruments
                    .iter()
                    .find(|i| i.id == r.instrument_id)
                    .map_or("?", |i| i.symbol.as_str());
                println!("{sym:<6} bid {:>10.2}  ask {:>10.2}  ({})", r.bid, r.ask, r.date);
            }
        }
        Command::Candles { symbol, interval, count } => {
            let inst = api.find_instrument(&symbol)?;
            println!("{} ({}) id {}", inst.symbol, inst.name, inst.id);
            for c in api.candles(inst.id, &interval, count)? {
                println!(
                    "{}  O {:>9.2}  H {:>9.2}  L {:>9.2}  C {:>9.2}  V {:.0}",
                    c.from_date, c.open, c.high, c.low, c.close, c.volume
                );
            }
        }
        Command::Buy { symbol, amount_usd } => {
            let inst = api.find_instrument(&symbol)?;
            let r = api.buy(inst.id, amount_usd)?;
            println!(
                "Demo buy of ${amount_usd:.2} {} accepted: order {} (reference {}).",
                inst.symbol, r.order_id, r.reference_id
            );
            println!("Run `portfolio` in a few seconds to see the position.");
        }
        Command::Close { position_id } => {
            let p = api.portfolio()?;
            let pos = p
                .positions
                .iter()
                .find(|x| x.position_id == position_id)
                .ok_or_else(|| anyhow::anyhow!("no open position {position_id}"))?;
            let order = api.close(position_id, pos.instrument_id)?;
            println!("Close of position {position_id} submitted: order {order}.");
        }
        Command::Backtest { symbols, fast, slow, capital, fee, days, csv } => {
            run_backtest(&api, &symbols, fast, slow, capital, fee, days, csv)?;
        }
        Command::Run { symbols, fast, slow, budget, max_position, max_orders, dry_run, log } => {
            let cfg = live::RunConfig {
                symbols: &symbols,
                fast,
                slow,
                limits: live::Limits { budget, max_position, max_orders },
                dry_run,
                log_path: &log,
            };
            live::run(&api, &cfg)?;
        }
    }
    Ok(())
}

fn pct(x: f64) -> String {
    format!("{:>7.1}%", x * 100.0)
}

fn print_stats(label: &str, s: &backtest::Stats) {
    println!(
        "  {label:<13} return {}  per year {}  max drawdown {}  Sharpe {:>5.2}",
        pct(s.total_return),
        pct(s.cagr),
        pct(s.max_drawdown),
        s.sharpe
    );
}

#[allow(clippy::too_many_arguments)]
fn run_backtest(
    api: &EtoroDemo,
    symbols: &[String],
    fast: usize,
    slow: usize,
    capital: f64,
    fee: f64,
    days: u32,
    csv: Option<std::path::PathBuf>,
) -> Result<()> {
    anyhow::ensure!(fast > 0 && fast < slow, "--fast must be smaller than --slow");
    let per_stock = capital / symbols.len() as f64;
    let params = backtest::Params { fast, slow, fee_per_trade: fee, capital: per_stock };
    println!(
        "Moving-average crossover {fast}/{slow}, ${per_stock:.0} per stock, ${fee:.2} per trade\n"
    );
    let mut reports = Vec::new();
    for sym in symbols {
        let inst = api.find_instrument(sym)?;
        let bars: Vec<backtest::Bar> = api
            .candles(inst.id, "OneDay", days)?
            .into_iter()
            .filter(|c| c.open.is_finite() && c.close.is_finite() && c.close > 0.0)
            .map(|c| backtest::Bar { date: c.from_date.chars().take(10).collect(), open: c.open, close: c.close })
            .collect();
        let Some(r) = backtest::run(&bars, params) else {
            println!("{}: only {} days of data, need more than {slow}; skipped\n", inst.symbol, bars.len());
            continue;
        };
        println!(
            "{} ({}), {} to {}: {} trades, ${:.0} fees, invested {:.0}% of days",
            inst.symbol, inst.name, r.start, r.end, r.trades, r.fees, r.exposure * 100.0
        );
        print_stats("strategy", &r.strategy);
        print_stats("buy and hold", &r.buy_and_hold);
        println!();
        reports.push(r);
    }
    anyhow::ensure!(!reports.is_empty(), "no stock had enough data");

    let combined = backtest::combine(&reports);
    let start = reports.iter().map(|r| r.strategy_start_capital()).sum::<f64>();
    let strat: Vec<f64> = combined.iter().map(|e| e.1).collect();
    let bh: Vec<f64> = combined.iter().map(|e| e.2).collect();
    if let (Some(first), Some(last)) = (combined.first(), combined.last()) {
        println!("All stocks together, {} to {}:", first.0, last.0);
        print_stats("strategy", &backtest::stats(&strat, start));
        print_stats("buy and hold", &backtest::stats(&bh, start));
    }
    if let Some(path) = csv {
        let mut out = String::from("date,strategy,buy_and_hold\n");
        for (d, s, b) in &combined {
            out.push_str(&format!("{d},{s:.2},{b:.2}\n"));
        }
        std::fs::write(&path, out)?;
        println!("\nEquity curve written to {}", path.display());
    }
    Ok(())
}
