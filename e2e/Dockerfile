FROM mcr.microsoft.com/playwright:v1.59.1-noble

WORKDIR /e2e

COPY package.json package-lock.json ./
RUN npm ci

COPY . .

ENTRYPOINT ["npx", "playwright", "test"]
