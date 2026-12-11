// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    port: 5173,
    proxy: {
      "/api": "http://127.0.0.1:8080",
      "/sso": "http://127.0.0.1:8080",
      // The OIDC provider's server endpoints. /oauth/consent and /oauth/logout are web app
      // pages, so they stay on Vite.
      "^/oauth/(authorize|token|revoke|jwks|userinfo|end_session)": "http://127.0.0.1:8080",
      // Discovery documents, and Discord account linking.
      "/.well-known": "http://127.0.0.1:8080",
      "/discord": "http://127.0.0.1:8080",
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
  },
});
