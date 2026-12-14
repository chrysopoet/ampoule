# ampoule-download

The download adapter ([ADR cz6e](../../docs/adr/2026-12-04-153039-cz6e-ampoule-sandboxes-for-commands-and-engines.md)): `HttpDownload` implements `ampoule_toolchain::Download` over HTTP and HTTPS, with ureq, rustls (its `aws-lc-rs` provider, whose key exchange offers the post-quantum hybrid X25519MLKEM768 first) and the web's root certificates, following redirects and with no limit on the size of a body. It decides nothing about what it fetched: the toolchain store checks each download against the catalog's digest or the vendor's. It depends on `ampoule-toolchain` and on no other ampoule crate.

Resolving a pack on this machine, which this crate's maintainer tool did before, is `ampoule toolchain lock` ([`ampoule-cli`](../ampoule-cli/README.md)), over the library of [`ampoule-toolchain`](../ampoule-toolchain/README.md).

## Tests

The download contract of [`ampoule-testkit`](../ampoule-testkit/README.md), against a server on the loopback, a redirect followed, and a TLS server on the loopback that accepts only X25519MLKEM768, which a download negotiates in a full handshake, without a retry.
