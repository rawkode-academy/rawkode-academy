# syntax=docker/dockerfile:1
#
# The Tartan forge in one image: the gateway (`tartan`, which also serves the built web
# interface and starts its Rivet engine), the `tt` CLI for operator tasks, walgit (the Git host)
# and the Rivet engine.
#
#   docker build -t tartan projects/tartan
#
# By default the container runs walgit and the forge side by side (`tartan-container all`); run
# `tartan-container gateway` or `tartan-container walgit` to split them. See
# docs/src/content/docs/container.mdx for the environment and volumes.

ARG DEBIAN_RELEASE=trixie
# Matches rust-toolchain.toml.
ARG RUST_VERSION=1.100.1
ARG NODE_VERSION=22

# ---- Rust toolchain: protoc and the well-known types for walgit, jq for extension packages ----
FROM docker.io/library/rust:${RUST_VERSION}-${DEBIAN_RELEASE} AS rust
RUN apt-get update \
	&& apt-get install -y --no-install-recommends jq libprotobuf-dev protobuf-compiler \
	&& rm -rf /var/lib/apt/lists/*

# ---- The first-party extensions and the fixture, as packages (scripts/build-extension.sh) ------
FROM rust AS extensions
# The version flake.nix's development shell has.
ARG WASM_TOOLS_VERSION=1.263.0
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
	cargo install --locked --root /usr/local wasm-tools --version "$WASM_TOOLS_VERSION"
WORKDIR /src
# Only what the extension crates read, so a change to the forge alone reuses this layer.
COPY extensions/ extensions/
COPY sdk/ sdk/
COPY wit/ wit/
COPY scripts/build-extension.sh scripts/
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
	rustup target add wasm32-unknown-unknown \
	&& for extension in issues kanban openspec adr reviews delivery fixture; do \
		CARGO_TARGET_DIR=/tmp/target scripts/build-extension.sh "extensions/$extension" "/out/$extension" >/dev/null; \
	done

# ---- The web interface (web/dist), served by the gateway from TARTAN_WEB_DIR ------------------
# The in-browser sandbox runs the extensions above, transpiled with jco.
FROM docker.io/library/node:${NODE_VERSION}-${DEBIAN_RELEASE}-slim AS web
WORKDIR /src/web
COPY web/ ./
COPY --from=extensions /out/ /tmp/packages/
RUN --mount=type=cache,target=/root/.npm \
	npm ci --no-audit --no-fund \
	&& TARTAN_EXTENSION_PACKAGES=/tmp/packages bash scripts/sandbox-extensions.sh \
	&& npm run build \
	&& test -f dist/index.html

# ---- tartan and tt -----------------------------------------------------------------------------
# The dependencies are compiled in a layer of their own (cargo-chef), keyed on the manifests and
# Cargo.lock only, so the build cache keeps them and a change to the forge recompiles only its
# own crates. A cache mount would not survive the CI runner.
FROM rust AS chef
ARG CARGO_CHEF_VERSION=0.1.78
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
	cargo install --locked --root /usr/local cargo-chef --version "$CARGO_CHEF_VERSION"
WORKDIR /src

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS tartan
ENV CARGO_PROFILE_RELEASE_DEBUG=0 \
	CARGO_PROFILE_RELEASE_STRIP=debuginfo
COPY --from=planner /src/recipe.json recipe.json
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
	cargo chef cook --release --locked -p tartan -p tt --recipe-path recipe.json
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
	cargo build --release --locked -p tartan -p tt \
	&& install -D -m 0755 target/release/tartan /out/tartan \
	&& install -D -m 0755 target/release/tt /out/tt

# ---- walgit-server, at the revision the end-to-end tests use (dev/walgit-rev) ------------------
FROM rust AS walgit
ARG WALGIT_REPOSITORY=https://github.com/tobi/walgit
COPY dev/walgit-rev /tmp/walgit-rev
WORKDIR /src/walgit
# walgit-server embeds walgit's own web UI only when web/dist exists; Tartan does not use it,
# so its build writes a placeholder instead.
RUN git init -q . \
	&& git fetch -q --depth 1 "$WALGIT_REPOSITORY" "$(cat /tmp/walgit-rev)" \
	&& git checkout -q FETCH_HEAD
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
	--mount=type=cache,target=/src/walgit/target \
	CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=debuginfo \
		cargo build --release --locked -p walgit-cli --bin walgit-server \
	&& install -D -m 0755 target/release/walgit-server /out/walgit-server

# ---- The Rivet engine, the version of the rivetkit crate, from its npm package ----------------
FROM rust AS rivet
ARG RIVET_ENGINE_VERSION=3.0.6
ARG RIVET_ENGINE_SHA512_AMD64=falMFCWA1YWzOKmywR+rdL5J+PxxfjrJ8um6ggiuUeBIZnyClzX0Zq/CD2GZFy6ZIG+VAcWaCzRoxnncXaRq/g==
ARG RIVET_ENGINE_SHA512_ARM64=m5jjE+5Ielvy+EQ5FE+Ry42Yyc0XLR4sn9Yig9M+mRIfPG7GTZVL3206mKugS94OhYafPfiCc+d+P8XYAL9E+Q==
ARG TARGETARCH
WORKDIR /tmp/rivet
RUN set -eu; \
	case "$TARGETARCH" in \
		amd64) arch=x64; sum="$RIVET_ENGINE_SHA512_AMD64" ;; \
		arm64) arch=arm64; sum="$RIVET_ENGINE_SHA512_ARM64" ;; \
		*) echo "no Rivet engine for $TARGETARCH" >&2; exit 1 ;; \
	esac; \
	package="engine-cli-linux-$arch-musl"; \
	curl -fsSL -o engine.tgz \
		"https://registry.npmjs.org/@rivetkit/$package/-/$package-$RIVET_ENGINE_VERSION.tgz"; \
	echo "$sum" | base64 -d > expected; \
	openssl dgst -sha512 -binary engine.tgz | cmp -s - expected \
		|| { echo "Rivet engine checksum mismatch" >&2; exit 1; }; \
	tar xzf engine.tgz package/rivet-engine; \
	install -D -m 0755 package/rivet-engine /out/rivet-engine

# ---- Private loopback MCP adapter -------------------------------------------------------------
FROM docker.io/library/node:24-${DEBIAN_RELEASE}-slim AS mcp
WORKDIR /app
COPY mcp/package*.json ./
RUN --mount=type=cache,target=/root/.npm npm ci --ignore-scripts --omit=dev --no-audit --no-fund
COPY mcp/server.js mcp/harness.js mcp/server.test.js ./
RUN npm test

# ---- The runtime -------------------------------------------------------------------------------
# trixie's git is 2.47, which walgit needs on the server.
FROM docker.io/library/debian:${DEBIAN_RELEASE}-slim AS runtime-base
RUN apt-get update \
	&& apt-get install -y --no-install-recommends ca-certificates curl git openssh-client tini libstdc++6 \
	&& rm -rf /var/lib/apt/lists/*

FROM runtime-base
ARG SOURCE_URL=""
LABEL org.opencontainers.image.title="Tartan" \
	org.opencontainers.image.description="A Git forge configured as code, extended with WebAssembly" \
	org.opencontainers.image.licenses="AGPL-3.0-or-later" \
	org.opencontainers.image.source="${SOURCE_URL}"

RUN useradd --system --uid 10001 --user-group --home-dir /var/lib/tartan --create-home tartan \
	&& mkdir -p /etc/tartan \
	&& chown tartan:tartan /var/lib/tartan

COPY --from=mcp /usr/local/bin/node /usr/local/bin/node
COPY --from=mcp /app/node_modules /usr/share/tartan/mcp/node_modules
COPY --from=mcp --chmod=0644 /app/package.json /app/server.js /usr/share/tartan/mcp/
COPY --from=tartan /out/ /usr/local/bin/
COPY --from=walgit /out/ /usr/local/bin/
COPY --from=rivet /out/ /usr/local/bin/
COPY --from=web /src/web/dist /usr/share/tartan/web
COPY container/ /usr/share/tartan/
COPY --chmod=0755 container/tartan-container /usr/local/bin/tartan-container

# Everything that must survive a restart is under /var/lib/tartan: the Rivet engine's data (every
# actor's state: accounts, repositories, issues) in .rivetkit, the disposable Git caches beside it.
# Git objects, the CUE registry and extension packages live in the S3 bucket.
ENV HOME=/var/lib/tartan \
	TARTAN_LISTEN=0.0.0.0:8080 \
	CUE_REGISTRY=127.0.0.1:8080+insecure \
	TARTAN_CUENV_CACHE=/usr/share/tartan/provider-types \
	TARTAN_WEB_DIR=/usr/share/tartan/web \
	TARTAN_CONFIG=/etc/tartan/forge.cue \
	TARTAN_STATE_DIR=/var/lib/tartan/state \
	TARTAN_GIT_HOST_URL=http://127.0.0.1:9200 \
	RIVET_ENGINE_BINARY_PATH=/usr/local/bin/rivet-engine \
	RIVETKIT_STORAGE_PATH=/var/lib/tartan \
	WALGIT_CONFIG=/usr/share/tartan/walgit.toml \
	RUST_LOG=info

USER tartan
# Verify that the runtime user can load the adapter and its dependencies.
RUN node --input-type=module -e 'import "/usr/share/tartan/mcp/server.js"'
WORKDIR /var/lib/tartan
VOLUME ["/var/lib/tartan"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=60s \
	CMD curl -fsS http://127.0.0.1:8080/-/health || exit 1
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/tartan-container"]
CMD ["all"]
