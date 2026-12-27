import { defineConfig, type Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import { execSync } from 'child_process'
import { resolve } from 'path'

const gitHash = process.env.GIT_HASH
  || (() => { try { return execSync('git rev-parse --short HEAD').toString().trim(); } catch { return 'dev'; } })();

// Version shown in the app: APP_VERSION (the release tag, such as "v2.1.0" → 2.1.0, passed by CI), or
// "dev" for every other build
const appVersion = process.env.APP_VERSION?.trim().replace(/^v/i, '') || 'dev';

// Unique per build so redeploys of the same commit (or GIT_HASH=dev) are still detected
const buildId = `${gitHash}-${Date.now().toString(36)}`;

function versionFile(): Plugin {
  return {
    name: 'version-file',
    apply: 'build',
    generateBundle() {
      this.emitFile({ type: 'asset', fileName: 'version.json', source: JSON.stringify({ buildId, version: appVersion, commit: gitHash }) });
    },
  };
}

// https://vite.dev/config/
export default defineConfig({
  plugins: [react(), versionFile()],
  define: {
    __GIT_HASH__: JSON.stringify(gitHash),
    __BUILD_ID__: JSON.stringify(buildId),
    __APP_VERSION__: JSON.stringify(appVersion),
    __DEMO__: JSON.stringify(process.env.DEMO === '1'),
  },
  build: {
    chunkSizeWarningLimit: 3000,
    rolldownOptions: {
      // Directives such as "use no memo" in dependencies mean nothing here: no React compiler, no server components
      checks: { moduleLevelDirective: false },
      input: {
        main: resolve(import.meta.dirname, 'index.html'),
        silentRenew: resolve(import.meta.dirname, 'silent-renew.html'),
      },
    },
  },
  server: {
    proxy: {
      '/api': {
        target: process.env.API_TARGET || 'http://localhost:5130',
        changeOrigin: true,
      },
      '/metrics': {
        target: process.env.API_TARGET || 'http://localhost:5130',
        changeOrigin: true,
      },
    },
  },
})
