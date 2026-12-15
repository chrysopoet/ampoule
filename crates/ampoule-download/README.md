# ampoule-download

The download adapter ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): `HttpDownload` implements potion's bootstrap `Fetch` (re-exported with `FetchFailed`) over HTTP and HTTPS, with ureq, rustls (its `aws-lc-rs` provider, whose key exchange offers the post-quantum hybrid X25519MLKEM768 first) and the web's root certificates, following redirects and with no limit on the size of a body. It decides nothing about what it fetched: potion's bootstrap checks every package against its pinned SHA-256. It depends on `potion-apk` and on no ampoule crate. It fetches the packages of the bootstrap root only, the root of the first userland install on a machine; a toolchain pack comes from potion's installers, which run in the install world.

## Tests

The download contract of [`ampoule-testkit`](../ampoule-testkit/README.md), against a server on the loopback, a redirect followed, and a TLS server on the loopback that accepts only X25519MLKEM768, which a download negotiates in a full handshake, without a retry.
