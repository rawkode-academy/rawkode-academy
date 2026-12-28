# Where OpenClaw runs commands: a shell and common tools behind an SSH server. It holds no secret, and in
# the cluster nothing but the home folder and /tmp is writable.
FROM node:24-slim AS node

FROM ubuntu:26.04 AS image
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl dnsutils fd-find file git jq less openssh-client \
      openssh-server patch python3 python3-pip python3-setuptools python3-venv ripgrep rsync sqlite3 tini tree unzip xz-utils zip \
    && rm -rf /var/lib/apt/lists/* /etc/ssh/ssh_host_* \
    && ln -s fdfind /usr/bin/fd \
    && useradd --uid 10002 --shell /bin/bash --create-home commands
COPY --from=node /usr/local/bin/node /usr/local/bin/
COPY --from=node /usr/local/lib/node_modules/npm /usr/local/lib/node_modules/npm
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx
COPY sshd_config /etc/ssh/sshd_config
COPY serve.sh /usr/local/bin/serve
USER 10002
WORKDIR /home/commands
EXPOSE 2222
ENTRYPOINT ["tini", "--", "serve"]

# `docker build --target test .` connects to it as OpenClaw does.
FROM image AS test
COPY test.sh /
RUN bash /test.sh

FROM image
