# Fails unless the forge's image has what the forge needs. Built from its provider types.
ARG IMAGE
FROM ${IMAGE}
COPY cuenv.lock /tmp/cuenv.lock
RUN set -eu; \
	cmp /tmp/cuenv.lock "$TARTAN_CUENV_CACHE/cuenv.lock"; \
	test "$(find "$TARTAN_CUENV_CACHE/cue.mod/gen" -name provider.cue | wc -l)" = "$(grep -c '^schema_digest = ' /tmp/cuenv.lock)"; \
	test -r "$TARTAN_WEB_DIR/index.html"; \
	tt --version; \
	rivet-engine --version; \
	for command in tartan walgit-server git; do command -v "$command"; done; \
	! ldd /usr/local/bin/tartan /usr/local/bin/walgit-server | grep 'not found'
