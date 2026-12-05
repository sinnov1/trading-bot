# trading-bot

A paper-trading bot for US stocks, written in Rust. It trades only on an
**eToro demo account (virtual money)**. There is no code path to a real-money
account.

## Status

Step 1 of the plan: connect to the eToro demo API. The CLI can read the demo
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
```

## Notes

- API docs: https://api-portal.etoro.com
- eToro's docs disagree on some field names, so responses are parsed
  tolerantly. If a command prints zeros or `NaN`, the live field names differ;
  run it and report the output.
- Rate limits: 20 demo orders per minute (open and close share the budget),
  120 market-data calls per minute.
