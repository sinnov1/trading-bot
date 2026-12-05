# trading-bot

A paper-trading bot for US stocks, written in Rust. It trades only on an
**eToro demo account (virtual money)**. There is no code path to a real-money
account.

## Status

Steps 1 to 3 of the plan: connect to the eToro demo API, backtest a first strategy, and run it daily on the demo account. The CLI can read the demo
portfolio, quotes and price history, and place and close demo market orders.
No strategy yet.

## Setup

1. Install Rust: https://rustup.rs
2. Get eToro API keys at https://www.etoro.com/settings/trade (your account
   must be verified). You need an API key with **demo trading** enabled and a
   user key for the demo portfolio.
3. Export them (never commit them):

   ```sh
   export ETORO_API_KEY=...
   export ETORO_USER_KEY=...
   ```

## Usage

```sh
cargo run -- portfolio                 # demo cash, P&L, open positions
cargo run -- quote AAPL MSFT           # current bid/ask
cargo run -- candles AAPL --count 30   # last 30 daily candles
cargo run -- buy AAPL 100              # demo buy $100 of AAPL
cargo run -- close <position-id>       # close a demo position
cargo run -- backtest AAPL MSFT NVDA GOOGL AMZN   # test the strategy on ~4 years of prices
```

## Strategy (step 2)

Moving-average crossover: hold a stock while its 50-day average closing price
is above its 200-day average, otherwise hold cash. The signal comes from a
day's close and is traded at the next day's open. `backtest` compares this to
simply buying and holding the same stocks, with a $1 fee per trade. Try other
settings with `--fast 20 --slow 100`, and save the daily equity curve with
`--csv equity.csv`. eToro serves at most 1000 daily candles, about 4 years.

## Notes

- API docs: https://api-portal.etoro.com
- eToro's docs disagree on some field names, so responses are parsed
  tolerantly. If a command prints zeros or `NaN`, the live field names differ;
  run it and report the output.
- Rate limits: 20 demo orders per minute (open and close share the budget),
  120 market-data calls per minute.

## Daily demo run (step 3)

`run` checks each stock's 50/200 signal from daily closes, compares it with
what the demo account holds, and buys or closes. Every decision is appended to
`logs/decisions.csv`.

```sh
cargo run -- run --dry-run      # show what it would do, place nothing
cargo run -- run                # trade AAPL MSFT NVDA GOOGL AMZN on the demo account
```

Limits (all flags): `--budget 10000` total invested, `--max-position 2500` per
stock, `--max-orders 5` per run. It never buys a stock that already has a
position or a pending order, and only trades the stocks you list.

Run it after the US close (22:00 Oslo time or later), so the day's candle is
complete. Orders then fill at the next open, as in the backtest.

### Run it automatically on a Mac

1. `cargo build --release`
2. Put your keys in `~/.trading-bot.env` (two `export` lines) and run
   `chmod 600 ~/.trading-bot.env`.
3. In `scripts/com.trading-bot.daily.plist`, replace `REPO` with this folder's
   full path, then:

   ```sh
   cp scripts/com.trading-bot.daily.plist ~/Library/LaunchAgents/
   launchctl load ~/Library/LaunchAgents/com.trading-bot.daily.plist
   ```

It runs Monday to Friday at 22:30 while the Mac is awake, and writes output to
`logs/run.log`. Stop it with `launchctl unload` on the same file.
