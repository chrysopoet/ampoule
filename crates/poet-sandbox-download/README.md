# poet-sandbox-download

The download adapter ([ADR cz6e](../../docs/adr/sandbox-architecture.md)): `HttpDownload` implements `poet-sandbox-packs`'s bootstrap `Fetch` (re-exported with `FetchFailed`) over HTTP and HTTPS, with ureq, rustls (its `aws-lc-rs` provider, whose key exchange offers the post-quantum hybrid X25519MLKEM768 first) and the web's root certificates, following redirects and with no limit on the size of a body. It decides nothing about what it fetched: `poet-sandbox-packs`'s bootstrap checks every package against its pinned SHA-256. It depends on `poet-sandbox-packs` and on no other `poet-sandbox` crate. It fetches the packages of the bootstrap root only, the root of the first userland install on a machine; a toolchain pack comes from `poet-sandbox-packs`'s installers, which run in the install world.

## Tests

The download contract of [`poet-sandbox-testkit`](../poet-sandbox-testkit/README.md), against a server on the loopback, a redirect followed, and a TLS server on the loopback that accepts only X25519MLKEM768, which a download negotiates in a full handshake, without a retry.
