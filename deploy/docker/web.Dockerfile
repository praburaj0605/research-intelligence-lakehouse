# syntax=docker/dockerfile:1
# Web UI (US-1.2): static build served by unprivileged nginx. One image for
# every environment: OIDC and API settings are read at start-up
# (web-entrypoint.sh writes /config.js and the server config to /tmp), so the
# root filesystem can be read-only.
#
# Hardening (TD-046): base images pinned by digest (Docker's own records,
# kept current by Dependabot); Node 24 LTS for the build; the official nginx
# stable image at runtime, running as its unprivileged user (101) with the
# package manager removed. Busybox stays: the entrypoint needs sh, the
# healthcheck needs wget.

FROM node:24-trixie-slim@sha256:4d00acb4bcc42c454c4eb801526f7ad7f772ea3bd4fd168c5cc2e384abcbb9d4 AS build
WORKDIR /src/apps/web
RUN corepack enable
COPY apps/web/package.json apps/web/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY apps/web ./
RUN pnpm build

FROM nginx:1.31-alpine-slim@sha256:16e1ee2677b0d3bd86f318c5d92e53e77fd84ee60a51313f712b805367059865
RUN rm -rf /sbin/apk /etc/apk /lib/apk /usr/share/apk /var/cache/apk /docker-entrypoint.sh /docker-entrypoint.d \
 && rm -rf /usr/share/nginx/html/*
COPY --from=build /src/apps/web/dist /usr/share/nginx/html
COPY deploy/docker/web-nginx.conf /etc/nginx/nginx.conf
COPY deploy/docker/web-entrypoint.sh /usr/local/bin/web-entrypoint.sh
USER 101:101
EXPOSE 8080
ENTRYPOINT ["/bin/sh", "/usr/local/bin/web-entrypoint.sh"]
