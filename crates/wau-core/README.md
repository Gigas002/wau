# wau-core

wau's domain and use cases: World of Warcraft addons from their sources, the catalogue,
matching the folders already installed, downloading and installing packages, the lock file
and the caches. It has no terminal and no command line; the `wau` binary is its frontend.

May depend on: no other crate of this workspace; restricted libraries: `reqwest`,
`serde_json`, `toml` ([docs/CRATES.md](../../docs/CRATES.md)).

| Module | What |
| ------ | ---- |
| `model` | Game flavours, WoW install products, strategies, addon definitions (`Defn`) |
| `config` | `config.toml` and the profiles |
| `sources` | The `Resolver` trait and the sources: `curse`, `github`, `tukui`, `wowi`, `wago`, `git` (each a Cargo feature) |
| `catalogue` | The published addon catalogue and its fuzzy search |
| `matchers` | Matching untracked addon folders to catalogue entries |
| `pkg_management` | Install, update, remove, replace, pin |
| `pkg_archives` | Downloading, inspecting and extracting addon zips |
| `lockfile` | `lock.toml`: the installed packages and their history |
| `toc` | The `.toc` file parser |
| `http` | The HTTP client and its on-disk cache |
| `cache` | The cache directories: their sizes, cleaning them |
| `progress` | Progress reports, from the work to whoever shows them |
| `results`, `error` | Per-package outcomes; the errors that stop an operation |
| `fs` | Removing folders safely (trash or delete) |
