# Plakar with its S3 integration, and what makes consistent copies of our databases.
# Built from source: Plakar's ready-made integrations need an account at plakar.io.
FROM golang:1.27.5 AS plakar
ENV CGO_ENABLED=0 GOFLAGS=-trimpath PLAKAR=v1.1.8 PLAKAR_S3=v1.1.2 \
    XDG_DATA_HOME=/opt/plakar XDG_CACHE_HOME=/tmp/cache XDG_CONFIG_HOME=/tmp/config
RUN go install github.com/PlakarKorp/plakar@$PLAKAR
WORKDIR /s3
RUN set -eu; \
    for part in importer exporter storage; do \
      go install github.com/PlakarKorp/integration-s3/plugin/$part@$PLAKAR_S3; \
    done; \
    cp -r /go/pkg/mod/github.com/\!plakar\!korp/integration-s3@$PLAKAR_S3/. .; \
    chmod -R u+w .; \
    mv /go/bin/importer s3Importer; mv /go/bin/exporter s3Exporter; mv /go/bin/storage s3Storage; \
    plakar pkg create ./manifest.yaml $PLAKAR_S3; \
    plakar pkg add -allow-unsigned ./s3_${PLAKAR_S3}_linux_amd64.ptar

FROM litestream/litestream:0.5.21 AS litestream

FROM ubuntu:26.04 AS image
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates curl jq sqlite3 tini \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 --home-dir /work --no-create-home backups
COPY --from=plakar /go/bin/plakar /usr/local/bin/
COPY --from=plakar --chown=10001:10001 /opt/plakar /opt/plakar
COPY --from=litestream /usr/local/bin/litestream /usr/local/bin/
COPY backups.sh /usr/local/bin/backups
# Everything Plakar writes besides the store goes under /work, a volume that may be lost.
ENV XDG_DATA_HOME=/opt/plakar XDG_CONFIG_HOME=/work/config XDG_CACHE_HOME=/work/cache TMPDIR=/work/tmp
USER 10001
WORKDIR /work
ENTRYPOINT ["tini", "--", "backups"]

# `docker build --target test .` backs up and restores with the image, against an S3 server beside it.
# As in the cluster, nothing but /work is writable.
FROM image AS test-base
COPY --from=versity/versitygw:v1.12.0 /usr/local/bin/versitygw /usr/local/bin/
COPY test.sh check-notes.sh /
USER 0
RUN chmod -R a-w /opt/plakar && chmod 755 /tmp /var/tmp && chmod 777 /work
USER 10001

FROM test-base AS test-tartan
RUN bash /test.sh tartan

FROM test-base AS test-others
RUN bash /test.sh others

FROM scratch AS test
COPY --from=test-tartan /test.sh /tartan
COPY --from=test-others /test.sh /others

FROM image
