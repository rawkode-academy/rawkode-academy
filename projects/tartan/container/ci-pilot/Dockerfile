# syntax=docker/dockerfile:1
#
# Digest-pinnable Linux amd64 pilot CI runner image for Tartan on Namespace Compute.
#
# Build from the monorepo root so `projects/tartan/flake.nix`, `projects/tartan/docs/package*.json`,
# and root `cuenv.lock` (for pre-baked `cue.mod/gen` provider schemas) are in context:
#
#   docker build --platform linux/amd64 \
#     -f projects/tartan/container/ci-pilot/Dockerfile \
#     -t ghcr.io/rawkode-academy/tartan/ci-pilot:latest \
#     .
#
# The manual Tartan pilot pipeline builds a candidate in its own quarantine.
# The mirror still publishes the active image until a cold pull and recovery
# have both been verified. Both callers must select linux/amd64.

ARG DEBIAN_RELEASE=trixie
# Matches projects/tartan/rust-toolchain.toml.
ARG RUST_VERSION=1.100.1
ARG NODE_VERSION=22
ARG NIX_VERSION=2.28.3
ARG CUENV_VERSION=0.94.0
# SHA-256 of the release asset cuenv-linux-x64 (matches GitHub's asset digest). Change both together.
ARG CUENV_SHA256_AMD64=8549fb657a87e4f661c5b3cf926e778b77380c7b8ca55fbb9574d605e6a2fc83
ARG CUENV_DOWNLOAD_URL=""
# Rootless BuildKit for image tasks (see "Images from CI" in docs/ci.mdx). Change both together.
ARG BUILDKIT_IMAGE=docker.io/moby/buildkit:v0.35.2-rootless@sha256:0d706fe3ed5604c894881c3c2b15a15f786f90520c3e40d3954b93c03db52585

# All four apt stages must work with the VM's HTTPS-only egress.
# Debian slim has no CA bundle. Bootstrap it from the same digest-pinned
# BuildKit image we already ship. Keep the Debian archive signature checks.
# apt looks for hashed certificates in a folder unless it is told of the file.
FROM ${BUILDKIT_IMAGE} AS buildkit
FROM docker.io/library/debian:${DEBIAN_RELEASE}-slim AS debian-https
ARG TARGETARCH
COPY --from=buildkit /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
RUN test "$TARGETARCH" = amd64 \
	&& sed -i 's|^URIs: http://deb.debian.org/|URIs: https://deb.debian.org/|' /etc/apt/sources.list.d/debian.sources \
	&& grep -q '^URIs: https://deb.debian.org/' /etc/apt/sources.list.d/debian.sources \
	&& ! grep -q '^URIs: http://' /etc/apt/sources.list.d/debian.sources \
	&& echo 'Acquire::https::CaInfo "/etc/ssl/certs/ca-certificates.crt";' > /etc/apt/apt.conf.d/99https-ca

# ---- Stage 1: Build tartan-attempt-bootstrap (zero unsafe) -------------------------------------
FROM docker.io/library/rust:${RUST_VERSION}-${DEBIAN_RELEASE} AS bootstrap-builder
WORKDIR /src/projects/tartan
COPY projects/tartan/Cargo.toml projects/tartan/Cargo.lock projects/tartan/rust-toolchain.toml ./
COPY projects/tartan/crates/ ./crates/
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
	--mount=type=cache,target=/src/projects/tartan/target \
	CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=debuginfo \
		cargo build --release --locked -p tartan-attempt-bootstrap \
	&& install -D -o root -g root -m 0755 \
		target/release/tartan-attempt-bootstrap /out/tartan-attempt-bootstrap \
	&& install -D -o root -g root -m 0755 \
		target/release/tartan-cache-credential /out/tartan-cache-credential

# ---- Stage 2: Download and SHA-256-verify pinned cuenv binary ----------------------------------
FROM debian-https AS cuenv-fetch
ARG CUENV_VERSION
ARG CUENV_SHA256_AMD64
ARG CUENV_DOWNLOAD_URL
RUN apt-get update \
	&& apt-get install -y --no-install-recommends ca-certificates curl tar gzip \
	&& rm -rf /var/lib/apt/lists/*
WORKDIR /tmp/cuenv
RUN set -eu; \
	test -n "$CUENV_VERSION" || { echo "CUENV_VERSION build-arg is required" >&2; exit 1; }; \
	test -n "$CUENV_SHA256_AMD64" || { echo "CUENV_SHA256_AMD64 build-arg is required (refusing unverified binary)" >&2; exit 1; }; \
	url="${CUENV_DOWNLOAD_URL:-https://github.com/cuenv/cuenv/releases/download/${CUENV_VERSION}/cuenv-linux-x64}"; \
	curl -fsSL -o cuenv.archive "$url"; \
	printf '%s  cuenv.archive\n' "$CUENV_SHA256_AMD64" | sha256sum -c -; \
	if tar -tzf cuenv.archive >/dev/null 2>&1; then \
		tar -xzf cuenv.archive; \
		bin="$(find . -maxdepth 3 -type f -name cuenv | head -n 1)"; \
		test -n "$bin" || { echo "cuenv binary not found inside archive" >&2; exit 1; }; \
	else \
		bin="cuenv.archive"; \
	fi; \
	install -D -o root -g root -m 0755 "$bin" /out/cuenv; \
	/out/cuenv --version

# ---- Stage 3: Pre-bake read-only offline npm cache for projects/tartan/docs --------------------
FROM docker.io/library/node:${NODE_VERSION}-${DEBIAN_RELEASE}-slim AS npm-cache
WORKDIR /tmp/docs
COPY projects/tartan/docs/package.json projects/tartan/docs/package-lock.json ./
RUN mkdir -p /opt/tartan-cache/npm \
	&& npm ci --no-audit --no-fund --ignore-scripts --cache /opt/tartan-cache/npm \
	&& rm -rf node_modules \
	&& chmod -R a-w,a+rX /opt/tartan-cache/npm

# ---- Stage 4: Pre-bake Nix closure for projects/tartan/flake.nix ---------------------------------
FROM docker.io/nixos/nix:${NIX_VERSION} AS nix-closure
WORKDIR /tmp/flake
COPY projects/tartan/flake.nix projects/tartan/flake.lock ./
RUN nix --extra-experimental-features "nix-command flakes" \
		print-dev-env --no-write-lock-file . >/dev/null \
	&& nix --extra-experimental-features "nix-command flakes" \
		develop --no-write-lock-file . --command sh -c 'node --version && npm --version && git --version && cue version'

# ---- The Academy monorepo's provider lock --------------------------------------------------------
# A build context named `monorepo` takes this stage's place. candidate.sh gives one with the files of
# a named commit, so Tartan can build this image from a repository of its own.
FROM scratch AS monorepo
COPY cue.mod/module.cue ./cue.mod/
COPY cuenv.lock env.cue ./

# ---- Stage 5: Pre-bake locked cue.mod/gen ------------------------------------------------------
# Gitignored Terraform provider CUE schemas from root cuenv.lock (M0 finding), so pristine
# restricted-egress checkouts pass `cuenv ci` with `checkout.require_clean: true`. This runs on
# Debian, not the nixos/nix image: the cuenv release binary links the system glibc loader
# (/lib64/ld-linux-x86-64.so.2), which nixos/nix does not have (exit 127).
FROM debian-https AS cue-gen
RUN apt-get update \
	&& apt-get install -y --no-install-recommends ca-certificates git \
	&& rm -rf /var/lib/apt/lists/*
COPY --from=cuenv-fetch /out/cuenv /usr/local/bin/cuenv
WORKDIR /tmp/monorepo
COPY --from=monorepo / ./
# Full sync also validates the pinned provider archives and executables.
# Give it an isolated public cache. Never copy the builder's home, credentials,
# state, CLI configuration or a previous attempt's working directory.
ENV TF_PLUGIN_CACHE_DIR=/opt/tartan-cache/providers
RUN mkdir -p /opt/tartan-cache/cue-gen "$TF_PLUGIN_CACHE_DIR" \
	&& cuenv sync infrastructure \
	&& test -d cue.mod/gen/registry.terraform.io \
	&& test -d "$TF_PLUGIN_CACHE_DIR/registry.terraform.io" \
	&& cp -a cue.mod/gen/. /opt/tartan-cache/cue-gen/ \
	&& chmod -R a-w,a+rX /opt/tartan-cache/cue-gen "$TF_PLUGIN_CACHE_DIR"
# A partial cache must fail the image build, before any restricted pull.
RUN --network=none cuenv sync infrastructure --check

# ---- Stage 6: Portable newuidmap/newgidmap for runners on a bare VM ----------------------------
# Rootless BuildKit maps the runner's /etc/subuid range with setuid newuidmap/newgidmap. A runner
# on a Namespace VM (`runner: "vm"`) gets the image's files copied onto a minimal BusyBox system
# without them, so they ship here with their own glibc: the loader and every library they link sit
# in /opt/tartan-uidmap/lib, named by absolute interpreter and RPATH (setuid ignores
# LD_LIBRARY_PATH), all root-owned and outside the runner-owned Nix store.
FROM debian-https AS uidmap
RUN apt-get update \
	&& apt-get install -y --no-install-recommends uidmap patchelf \
	&& rm -rf /var/lib/apt/lists/*
RUN set -eu; \
	out=/opt/tartan-uidmap; mkdir -p "$out/bin" "$out/lib"; \
	for tool in newuidmap newgidmap; do \
		cp /usr/bin/$tool "$out/bin/$tool"; \
		ldd /usr/bin/$tool | awk '/=> \//{print $3} /^\t\/lib/{print $1}' \
			| xargs -r -I{} cp -L {} "$out/lib/"; \
	done; \
	cp -L /lib64/ld-linux-x86-64.so.2 "$out/lib/ld-linux-x86-64.so.2"; \
	for tool in newuidmap newgidmap; do \
		patchelf --set-interpreter "$out/lib/ld-linux-x86-64.so.2" --force-rpath --set-rpath "$out/lib" "$out/bin/$tool"; \
	done; \
	chown -R root:root "$out"; chmod 0755 "$out" "$out/bin" "$out/lib"; chmod 4755 "$out/bin/"*; \
	env -i "$out/bin/newuidmap" 2>&1 | grep -q usage

# ---- Stage 7: Ephemeral pilot runner runtime ---------------------------------------------------
FROM debian-https AS runtime
ARG CUENV_VERSION
LABEL org.opencontainers.image.title="Tartan CI Pilot Runner" \
	org.opencontainers.image.description="Digest-pinnable ephemeral CI runner image for Tartan on Namespace Compute" \
	org.opencontainers.image.licenses="AGPL-3.0-or-later" \
	academy.rawkode.tartan.cuenv_version="${CUENV_VERSION}"

RUN apt-get update \
	&& apt-get install -y --no-install-recommends \
		bash \
		ca-certificates \
		curl \
		git \
		libstdc++6 \
		uidmap \
		xz-utils \
	&& rm -rf /var/lib/apt/lists/* \
	&& groupadd --gid 1000 runner \
	&& useradd --uid 1000 --gid 1000 --home-dir /workspace/runtime/home --shell /bin/bash runner \
	&& echo 'runner:100000:65536' > /etc/subuid \
	&& echo 'runner:100000:65536' > /etc/subgid \
	&& find / -xdev -perm /6000 -type f ! -path /usr/bin/newuidmap ! -path /usr/bin/newgidmap \
		-exec chmod ug-s {} + \
	&& test -u /usr/bin/newuidmap && test -u /usr/bin/newgidmap \
	&& mkdir -p /workspace /run/tartan-control /opt/tartan-cache \
	&& chown root:root /run/tartan-control \
	&& chmod 0755 /workspace /run/tartan-control /opt/tartan-cache

# Pinned binaries owned by root:root (0755); unprivileged runner UID 1000 cannot modify them.
COPY --from=bootstrap-builder --chown=root:root --chmod=0755 /out/tartan-attempt-bootstrap /usr/local/bin/tartan-attempt-bootstrap
COPY --from=bootstrap-builder --chown=root:root --chmod=0755 /out/tartan-cache-credential /usr/local/bin/tartan-cache-credential
COPY --from=cuenv-fetch --chown=root:root --chmod=0755 /out/cuenv /usr/local/bin/cuenv

# Rootless, daemonless BuildKit: an image task runs `buildctl-daemonless.sh build ...` as UID 1000,
# which starts buildkitd under rootlesskit for the one build and pushes with $DOCKER_CONFIG.
COPY --from=uidmap /opt/tartan-uidmap /opt/tartan-uidmap
COPY --from=buildkit --chown=root:root --chmod=0755 \
	/usr/bin/buildctl /usr/bin/buildctl-daemonless.sh /usr/bin/buildkitd \
	/usr/bin/buildkit-runc /usr/bin/rootlesskit /usr/local/bin/

# The Nix store belongs to the runner, as explained below. Give it its owner here: a later
# `chown -R` writes every file into another layer, which is 1.5 GB more for each build to fetch.
COPY --from=nix-closure --chown=runner:runner /nix /nix
# Pre-baked read-only caches (strictly separate from /workspace/src and never shared across VMs).
COPY --from=npm-cache --chown=root:root /opt/tartan-cache/npm /opt/tartan-cache/npm
COPY --from=cue-gen --chown=root:root /opt/tartan-cache/cue-gen /opt/tartan-cache/cue-gen
COPY --from=cue-gen --chown=root:root /opt/tartan-cache/providers /opt/tartan-cache/providers

# Single-user Nix owned by the runner (UID 1000), no `nix-daemon`. The store must be writable:
# `hooks.onEnter.nix` runs `nix print-dev-env` on a flake inside the checkout's git tree, and Nix
# copies that source into the store before it evaluates, which a read-only store refuses (the
# hook exits 1). The VM and its store are thrown away after the one attempt.
# Without `flake-registry`, resolving any name, even one that `--inputs-from` pins, first downloads
# the global registry from channels.nixos.org, which a job can't reach, and fails.
# `build-dir` keeps builds on the machine's disk. Nix would use /tmp, which is a 4 GB tmpfs on a
# Namespace machine: a larger build fills it, or takes the memory the compilers need.
RUN mkdir -p /etc/nix \
	&& install -d -o runner -g runner /nix /nix/var/nix/builds \
	&& printf 'experimental-features = nix-command flakes\nsandbox = false\nbuild-users-group =\nflake-registry =\nbuild-dir = /nix/var/nix/builds\n' > /etc/nix/nix.conf \
	&& chmod 0644 /etc/nix/nix.conf \
	&& test -z "$(find /nix \( ! -user runner -o ! -group runner \) -print -quit)" \
	&& chmod -R a-w /opt/tartan-cache/npm /opt/tartan-cache/cue-gen

ENV PATH="/nix/var/nix/profiles/default/bin:/usr/local/bin:/usr/bin:/bin" \
	NIX_SSL_CERT_FILE="/etc/ssl/certs/ca-certificates.crt" \
	SSL_CERT_FILE="/etc/ssl/certs/ca-certificates.crt"

# Verify the runner (UID 1000) can use the pre-baked store, writing to it included.
RUN su -s /bin/bash runner -c 'nix --version && nix store add-file /etc/nix/nix.conf >/dev/null \
	&& test "$(nix config show build-dir)" = /nix/var/nix/builds && test -w /nix/var/nix/builds'

# Container PID 1 starts in `--standby` mode so `CommandService/RunCommandSync` invokes the actual
# attempt (`tartan-attempt-bootstrap --spec-b64 ...`) strictly once; bootstrap runs as UID 0 to
# keep /run/tartan-control/context.json root-owned (0444) and drops privileges (UID/GID 1000,
# supplementary groups cleared) before spawning `cuenv ci`.
USER root
WORKDIR /workspace
ENTRYPOINT ["/usr/local/bin/tartan-attempt-bootstrap"]
CMD ["--standby"]
