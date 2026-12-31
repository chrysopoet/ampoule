# poet-sandbox-packs

Toolchain and userland packs for `poet-sandbox`:

- **Core (`poet_sandbox_packs::core` and crate-root re-exports):** detects what toolchains a project needs from its own files (`rust-toolchain.toml`, `package.json`, `go.mod`, `.python-version`, `pyproject.toml`, shared `mise`/asdf markers), parses and checks pack locks, infers dependency registry hosts, and defines the `Installer`, `InstallWorld`, `Store`, and `Host` ports.
- **Host & store adapters (`fs`, `host`, `store`):** reads project directories (`fs::Folder`), hashes host toolchain folders (`host::FolderHost`), and stores verified packs as `poet-vm-image` / `poet-vm-layer` snapshots (`store::FolderStore`).
- **Pinned installers (`apk`, `rust`, `node`, `python`, `go`):** Wolfi Linux userland (`apk::ApkInstaller` and `apk::bootstrap`) plus official Rust, Node, Python, and Go installers.
- **Sandbox pack orchestration (crate root):** `PackRef`, `Packs`, `ReadyPack`, `CaseFolder`, `bootstrap`, and lockfile helpers that keep read-only disk images mounted at `/toolchains/<kind>` in `poet-sandbox` worlds.
- **Test support (`testkit`, behind `feature = "testkit"`):** in-memory fakes (`FakeProject`, `FakeWorld`, `FakeStore`) and port contracts.
