# Finance dispatch host test

From the backend root, run

```sh
python3 -B scripts/finance_qa/run.py
```

To also verify the field names and basic JSON types of every successful snapshot against a paired iOS checkout, run

```sh
python3 -B scripts/finance_qa/run.py --swift ../lattice-mobile-main/Sources/Models/AgencyFinance.swift
```

The runner needs Python 3 with SQLite 3.38 or newer, and native Cargo with the dependencies in `Cargo.toml.in` already cached. Cargo runs offline in a temporary directory. A non-default backend root can be selected with `--backend PATH`. All data is synthetic.

The runner copies the actual `finance_http.rs`, `finance_command.rs`, `active_sale_payment_projection.rs` and `finance/*.sql` from the selected checkout on every run. A test-only Rust adapter substitutes request and response types, calls the real dispatch function, and sends each prepared batch to a local SQLite transaction. The tests cover role and device boundaries, retries, stale revisions, cashier requests, transfer custody, partial and full payments, supplier invoices, expenses, refunds, and owner reconciliation.

This test does not run Cloudflare Workers, compile the iOS app, contact any payment provider, or check Swift custom decoding. Run the usual WASM build and Xcode simulator checks before release.
