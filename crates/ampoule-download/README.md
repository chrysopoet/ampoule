# ampoule-download

The download adapter ([ADR 0027](../../docs/adr/0027-toolchain-packs-as-built.md)): `HttpDownload` implements `ampoule_toolchain::Download` over HTTP and HTTPS, with ureq, rustls (its `aws-lc-rs` provider, whose key exchange offers the post-quantum hybrid X25519MLKEM768 first, [ADR 0044](../../docs/adr/0044-post-quantum-cryptography.md)) and the web's root certificates, following redirects and with no limit on the size of a body. It decides nothing about what it fetched: the toolchain store checks each download against the catalog's digest or the vendor's. It depends on `ampoule-toolchain` and on no other ampoule crate.

Resolving a pack on this machine, which this crate's maintainer tool did before, is `ampoule toolchain lock` ([`ampoule-cli`](../ampoule-cli/README.md), [ADR 0036](../../docs/adr/0036-toolchain-versions-resolved-on-the-users-machine.md)), over the library of [`ampoule-toolchain`](../ampoule-toolchain/README.md).

## Tests

The download contract of [`ampoule-testkit`](../ampoule-testkit/README.md), against a server on the loopback, a redirect followed, and a TLS server on the loopback that accepts only X25519MLKEM768, which a download negotiates in a full handshake, without a retry.
