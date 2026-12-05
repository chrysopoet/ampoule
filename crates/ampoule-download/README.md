# ampoule-download

The download adapter ([ADR 0030](../../docs/adr/0030-toolchain-packs-as-built.md)): `HttpDownload` implements `ampoule_toolchain::Download` over HTTP and HTTPS, with ureq, rustls and the web's root certificates, following redirects and with no limit on the size of a body. It decides nothing about what it fetched: the toolchain store checks each download against the catalog's digest. It depends on `ampoule-toolchain` and on no other ampoule crate.

## The catalog's maintainer tool

```sh
cargo run --release -p ampoule-download --bin ampoule-toolchain-catalog -- node 26.14.0
```

`ampoule-toolchain-catalog TOOL VERSION [ARCH]` reads the vendor's published checksums (Node's `SHASUMS256.txt`, Go's release list at `go.dev/dl/?mode=json`, Rust's `channel-rust-VERSION.toml`), downloads each part, checks it, assembles the pack as a run would, and prints the lines to put in [`toolchains/catalog`](../../toolchains/catalog). It knows node, go, rust and zig (for which it also writes the C compiler pack's script lines); the architecture defaults to aarch64.

## Tests

The download contract of [`ampoule-testkit`](../ampoule-testkit/README.md), against a server on the loopback, and a redirect followed.
