# code.rawkode.academy on Fly.io, for the forge (fly.toml) and its engine (engine.toml): the
# published image, started as root only long enough to hand a Fly volume (mounted root-owned) to
# the tartan user and write the OAuth key file, then run as tartan exactly as the image does
# elsewhere. .github/workflows/tartan-container.yml passes the image it just published.
ARG TARTAN_IMAGE=ghcr.io/rawkode-academy/tartan:latest
FROM ${TARTAN_IMAGE}

USER root
COPY --chmod=0755 entrypoint.sh /usr/local/bin/tartan-fly
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/tartan-fly"]
CMD ["all"]
