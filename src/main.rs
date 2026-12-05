mod etoro;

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
    }
    Ok(())
}
