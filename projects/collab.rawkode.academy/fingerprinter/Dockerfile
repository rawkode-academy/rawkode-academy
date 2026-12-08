# Cloudflare Container for fingerprinter/worker.ts. The build context is the portal directory so the job can reach src/lib/fingerprint.ts.
#   wrangler builds this image on deploy (fingerprinter/wrangler.jsonc, context: the portal directory).
FROM docker.io/library/node:24-slim

RUN apt-get update \
	&& apt-get install --yes --no-install-recommends ffmpeg ca-certificates \
	&& rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY src/lib/fingerprint.ts src/lib/audio-fingerprint.ts src/lib/
COPY fingerprinter/extract.ts fingerprinter/extract-audio.ts fingerprinter/job.ts fingerprinter/

USER node
CMD ["node", "fingerprinter/job.ts"]
