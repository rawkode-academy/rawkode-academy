# The container both job kinds run in (wrangler.jsonc: Mp3Job and TranscodeJob).
# Wrangler builds it on deploy. The job code is plain TypeScript run by Node.
FROM docker.io/library/node:24-slim

RUN apt-get update \
	&& apt-get install --yes --no-install-recommends ffmpeg ca-certificates \
	&& rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY container/ container/
COPY src/contracts.ts src/contracts.ts

# Scratch space for downloads, remuxes and HLS segments waiting to be uploaded.
RUN mkdir /work && chown node /work
USER node
CMD ["node", "container/job.ts"]
