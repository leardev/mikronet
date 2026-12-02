import { defineConfig, type Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import { execSync } from 'child_process'
import { readFileSync } from 'fs'
import { resolve } from 'path'

const gitHash = process.env.GIT_HASH
  || (() => { try { return execSync('git rev-parse --short HEAD').toString().trim(); } catch { return 'dev'; } })();

// Version shown in the app: MAJOR.MINOR.BUILD, e.g. 2.0.142.
// MAJOR.MINOR come from APP_VERSION (a release tag such as "v1.2") or else the "version" in package.json
// (its patch number is ignored); bump them with `npm version minor --no-git-tag-version`.
// BUILD is BUILD_NUMBER (CI passes the GitLab pipeline number) and "dev" for local builds.
const pkgVersion = (JSON.parse(readFileSync(resolve(import.meta.dirname, 'package.json'), 'utf8')) as { version: string }).version;
const [major = '0', minor = '0'] = (process.env.APP_VERSION?.trim() || pkgVersion).replace(/^v/i, '').split('.');
const buildNumber = process.env.BUILD_NUMBER?.trim() || 'dev';
const appVersion = `${major}.${minor}.${buildNumber}`;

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
  },
  build: {
    chunkSizeWarningLimit: 3000,
    rollupOptions: {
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
      '/hubs': {
        target: process.env.API_TARGET || 'http://localhost:5130',
        changeOrigin: true,
        ws: true,
      },
    },
  },
})
