# wau

The `wau` command line, the frontend of [libwau](../libwau/README.md): it reads the command
line, finds the config, asks, shows progress and prints the results. The addon logic is in
libwau.

May depend on: `libwau`; restricted libraries: `clap`, `dirs`, `indicatif`, `inquire`,
`serde_json`, `tracing-subscriber` ([docs/CRATES.md](../../docs/CRATES.md)).

| Module | What |
| ------ | ---- |
| `cli` | The command line (clap) |
| `ctx` | One profile's config, HTTP client and sources, assembled for a command |
| `app` | The commands, on libwau |
| `prompts` | Confirmations, choices and the search selection line |
| `progress` | Progress bars (indicatif) |
| `output` | Results and `list`, as text or JSON |
| `style` | Colours |
