# The `tt` command for Linux on x86, linked statically so that it runs on any distribution, and its
# checksum. Built from projects/tartan.
# Matches rust-toolchain.toml.
ARG RUST_VERSION=1.100.1
FROM docker.io/library/rust:${RUST_VERSION}-alpine AS build
WORKDIR /src
COPY . .
RUN CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=debuginfo cargo build --release --locked -p tt \
	&& mkdir /out \
	&& tar -czf /out/tt-linux-x86_64.tar.gz -C target/release tt \
	&& cd /out && sha256sum tt-linux-x86_64.tar.gz > tt-linux-x86_64.tar.gz.sha256

# On a distribution with another C library.
FROM docker.io/library/debian:trixie-slim AS check
COPY --from=build /out/ /out/
RUN cd /out && sha256sum -c tt-linux-x86_64.tar.gz.sha256 && tar -xzf tt-linux-x86_64.tar.gz -C /usr/local/bin && tt --version && touch /checked

FROM scratch
COPY --from=check /checked /checked
COPY --from=build /out/ /
