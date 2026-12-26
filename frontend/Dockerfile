FROM node:26.15.1-alpine AS build
WORKDIR /app
ARG GIT_HASH=dev
ARG APP_VERSION=
# 1 builds the demo, which answers the API itself (docs/demo.md)
ARG DEMO=
ENV GIT_HASH=${GIT_HASH} APP_VERSION=${APP_VERSION} DEMO=${DEMO}

COPY package.json package-lock.json ./
RUN npm ci

COPY . .
RUN npm run build

FROM nginx:1.31.11-alpine AS runtime
COPY --from=build /app/dist /usr/share/nginx/html
COPY nginx.conf /etc/nginx/conf.d/default.conf
COPY security-headers.conf /etc/nginx/security-headers.conf
COPY api-proxy.conf demo.conf /etc/nginx/
# The demo has no backend, and nginx doesn't start while a proxy target's name can't be resolved
ARG DEMO=
RUN if [ "$DEMO" = 1 ]; then mv /etc/nginx/demo.conf /etc/nginx/api-proxy.conf; fi
EXPOSE 80
