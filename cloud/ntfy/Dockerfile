# syntax=docker/dockerfile:1
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
# The ntfy server (src/life.ts starts it): the official image, pinned by its
# multi-arch digest so a deploy never picks up a new ntfy by surprise. Bump the
# tag and the digest together.
FROM binwiederhier/ntfy:v2.38.3@sha256:874299b207a9815e7a0cf551b3a094241db7604fa2d274bbd86f569154b6ea51

# SQLite makes the auth database but not its folder.
RUN mkdir -p /var/lib/ntfy
COPY server.yml /etc/ntfy/server.yml

EXPOSE 80
CMD ["serve", "--config", "/etc/ntfy/server.yml"]
