# ampoule-download

The download adapter ([ADR 0030](../../docs/adr/0030-toolchain-packs-as-built.md)): `HttpDownload` implements `ampoule_toolchain::Download` over HTTP and HTTPS, with ureq, rustls and the web's root certificates, following redirects and with no limit on the size of a body. It decides nothing about what it fetched: the toolchain store checks each download against the catalog's digest or the vendor's. It depends on `ampoule-toolchain` and on no other ampoule crate.

Resolving a pack on this machine, which this crate's maintainer tool did before, is `ampoule toolchain lock` ([`ampoule-cli`](../ampoule-cli/README.md), [ADR 0042](../../docs/adr/0042-toolchain-versions-resolved-on-the-users-machine.md)), over the library of [`ampoule-toolchain`](../ampoule-toolchain/README.md).

## Tests

The download contract of [`ampoule-testkit`](../ampoule-testkit/README.md), against a server on the loopback, and a redirect followed.
