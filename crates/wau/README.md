# wau

The `wau` command line, the frontend of [wau-core](../wau-core/README.md): it reads the
command line, finds the config, asks, shows progress and prints the results. The addon
logic is in wau-core.

May depend on: `wau-core`; restricted libraries: `clap`, `dirs`, `indicatif`, `inquire`,
`serde_json`, `tracing-subscriber` ([docs/CRATES.md](../../docs/CRATES.md)).

| Module | What |
| ------ | ---- |
| `cli` | The command line (clap) |
| `ctx` | One profile's config, HTTP client and sources, assembled for a command |
| `app` | The commands, on wau-core |
| `prompts` | Confirmations, choices and the search selection line |
| `progress` | Progress bars (indicatif) |
| `output` | Results and `list`, as text or JSON |
| `style` | Colours |
