# Build from the portal's directory so the job can reach src/lib/fingerprint.ts:
#   docker build -f fingerprinter/Dockerfile -t <registry>/platform/collab-fingerprint-job .
FROM docker.io/library/node:24-slim

RUN apt-get update \
	&& apt-get install --yes --no-install-recommends ffmpeg ca-certificates \
	&& rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY src/lib/fingerprint.ts src/lib/fingerprint.ts
COPY fingerprinter/extract.ts fingerprinter/job.ts fingerprinter/

USER node
CMD ["node", "fingerprinter/job.ts"]
