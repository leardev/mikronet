FROM node:24.19.0-alpine AS build
WORKDIR /app
ARG GIT_HASH=dev
ENV GIT_HASH=${GIT_HASH}

COPY package.json package-lock.json ./
RUN npm ci

COPY . .
RUN npm run build

FROM nginx:alpine AS runtime
COPY --from=build /app/dist /usr/share/nginx/html
COPY nginx.conf /etc/nginx/conf.d/default.conf
EXPOSE 80
