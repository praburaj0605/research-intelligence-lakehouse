# syntax=docker/dockerfile:1
# Web UI (US-1.2): static build served by unprivileged nginx. One image for
# every environment: OIDC and API settings are read at start-up
# (web-entrypoint.sh writes /config.js and the server config to /tmp), so the
# root filesystem can be read-only.
FROM node:22-bookworm-slim AS build
WORKDIR /src
RUN corepack enable
COPY apps/web/package.json apps/web/pnpm-lock.yaml apps/web/
RUN cd apps/web && pnpm install --frozen-lockfile
COPY apps/web apps/web
RUN cd apps/web && pnpm build

FROM nginxinc/nginx-unprivileged:1.29-alpine
COPY --from=build /src/apps/web/dist /usr/share/nginx/html
COPY deploy/docker/web-nginx.conf /etc/nginx/nginx.conf
COPY deploy/docker/web-entrypoint.sh /usr/local/bin/web-entrypoint.sh
USER 101
EXPOSE 8080
ENTRYPOINT ["/bin/sh", "/usr/local/bin/web-entrypoint.sh"]
