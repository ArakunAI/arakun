# syntax=docker/dockerfile:1
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
# A cloud machine (cloud/src/cloud_machine.ts): the system, git, Node.js and
# the compilers and tools agents usually need, and the scripts that start the
# machine. The build context is this folder: nothing else of the repository
# goes in, so only a change here makes a new image.
#
# No `arakun-server` and no agent CLIs. A snapshot restores only on the image
# it was taken from, so an image built for each release would start every
# machine from an empty disk after it (docs/adr/0005-a-cloud-machines-image-does-not-follow-releases.md). machine/update puts
# them on the machine's own disk at start, at the versions the Worker names,
# and keeps them there. The base is pinned by digest, so a rebuild of this
# file does not pick up another base by itself; scripts/deploy.mjs pushes an
# image only for a new content of this folder.
#
# Two users. `arakun` runs the server and holds its sign-in and relay key.
# `agent` runs the agents: the server starts an adapter through
# /opt/arakun/bin/claude-acp or codex-acp, which may only become `agent`, with
# no capabilities, and only to run an adapter, an agent's CLI, a terminal
# (/opt/arakun/bin/terminal) or bubblewrap around an adapter
# (/opt/arakun/bin/sandbox), so what a terminal makes is the agents'. Both are in the group `work`,
# which owns /work, where sessions start. Neither may write where the server
# and the adapters live (/var/opt/arakun, root's).
FROM node:24-trixie-slim@sha256:83079001d4ca6bf276035aa1c7b819b9542fc87a858a4fdc52ccc014bbf92143

ENV DEBIAN_FRONTEND=noninteractive \
    NPM_CONFIG_UPDATE_NOTIFIER=false \
    NPM_CONFIG_FUND=false
# openssl checks a release's signature (machine/update); sudo and setpriv
# (util-linux) start the agents as their own user, and bubblewrap keeps a
# sandboxed one to the folders the server lets it write. The container allows
# user namespaces to a user without capabilities, so bwrap needs no setuid.
RUN apt-get update && apt-get install -y --no-install-recommends \
      bubblewrap ca-certificates curl git openssl procps ripgrep sudo util-linux \
    && rm -rf /var/lib/apt/lists/*

# What agents reach for while they work. `agent` is not root and cannot add
# packages, so a build that needs a compiler or Python finds it here. pip installs
# into a venv (`python3 -m venv`): Debian refuses system-wide installs.
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential file jq less openssh-client pkg-config \
      python3 python3-pip python3-venv unzip xz-utils zip \
    && rm -rf /var/lib/apt/lists/*

# gh, from its release, checked against the hash in its checksums file (the
# image is linux/amd64 only). It reaches api.github.com through the Worker,
# which drops gh's token and adds one of its own (cloud/src/cloud_github.ts);
# as-agent gives gh a dummy token so it never asks anyone to log in. To bump
# it, take the hash from the release's gh_<version>_checksums.txt.
ARG GH_VERSION=2.106.1
ADD --checksum=sha256:1bbab1a7006c882dcfb729ea48dd592958b0a681b38da26692018f941955266d \
    https://github.com/cli/cli/releases/download/v${GH_VERSION}/gh_${GH_VERSION}_linux_amd64.tar.gz /tmp/gh.tar.gz
RUN tar -xzf /tmp/gh.tar.gz -C /tmp \
    && install -m 755 "/tmp/gh_${GH_VERSION}_linux_amd64/bin/gh" /usr/local/bin/gh \
    && rm -rf /tmp/gh.tar.gz "/tmp/gh_${GH_VERSION}_linux_amd64"

# The server sees into the agents' home through `work`, to tell whether they
# are signed in and what plugins and skills they have; it cannot write there.
# The sign-ins themselves stay the agents' alone (0600), and the server reads
# them as `agent` through the terminal program (core/src/agent/agent_files.rs).
RUN groupadd --system work \
    && useradd --create-home --shell /bin/bash --groups work arakun \
    && useradd --create-home --shell /bin/bash --groups work agent \
    && chown agent:work /home/agent \
    && chmod 750 /home/agent \
    && install -d -o agent -g work -m 2775 /work \
    && install -d -o arakun -g work -m 2770 /var/lib/arakun-sandboxes

# machine/run under the six names it answers to: the adapters, the terminals
# and the sandbox for the server, the CLIs on the PATH for the owner's sign-in.
# The server's path is the one `arakun-server status` is run at: a link to
# the version machine/update put on the disk.
COPY entrypoint.sh run as-agent model-env update /opt/arakun/bin/
COPY release-keys /opt/arakun/release-keys
COPY sudoers /etc/sudoers.d/arakun
RUN chown root:root /opt/arakun/bin/* /opt/arakun/release-keys /etc/sudoers.d/arakun \
    && chmod 755 /opt/arakun/bin/* \
    && chmod 644 /opt/arakun/release-keys \
    && ln -s /var/opt/arakun/server/current/arakun-server /usr/local/bin/arakun-server \
    && ln -s run /opt/arakun/bin/claude-acp \
    && ln -s run /opt/arakun/bin/codex-acp \
    && ln -s run /opt/arakun/bin/terminal \
    && ln -s run /opt/arakun/bin/sandbox \
    && ln -s /opt/arakun/bin/run /usr/local/bin/claude \
    && ln -s /opt/arakun/bin/run /usr/local/bin/codex \
    && chmod 440 /etc/sudoers.d/arakun \
    && visudo -cf /etc/sudoers.d/arakun

# git reaches GitHub over HTTPS only: that is where the Worker adds the token
# (cloud/src/cloud_github.ts), and the machine has no SSH key for GitHub.
RUN git config --system url."https://github.com/".insteadOf "git@github.com:" \
    && git config --system --add url."https://github.com/".insteadOf "ssh://git@github.com/"

# What the server clones and the worktrees it makes are `arakun`'s, what a
# terminal clones is `agent`'s, and both work in all of them: git refuses a
# repository another user owns unless it is trusted here.
RUN git config --system --add safe.directory '/work/*'

ENTRYPOINT ["/opt/arakun/bin/entrypoint.sh"]
