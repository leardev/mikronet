FROM node:26.14.0-alpine AS build
WORKDIR /app
ARG GIT_HASH=dev
ARG APP_VERSION=
ARG BUILD_NUMBER=dev
ENV GIT_HASH=${GIT_HASH} APP_VERSION=${APP_VERSION} BUILD_NUMBER=${BUILD_NUMBER}

COPY package.json package-lock.json ./
RUN npm ci

COPY . .
RUN npm run build

FROM nginx:alpine AS runtime
COPY --from=build /app/dist /usr/share/nginx/html
COPY nginx.conf /etc/nginx/conf.d/default.conf
COPY security-headers.conf /etc/nginx/security-headers.conf
EXPOSE 80
