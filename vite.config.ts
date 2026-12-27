import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// Tauri 开发时给前端固定端口，打包时直接输出到 dist 供 Rust 内嵌。
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    fs: {
      deny: [
        '.env',
        '.env.*',
        '*.{crt,pem}',
        '**/.git/**',
        '**/.mcp.json',
        '**/.LLSOAI/**',
        '**/*.log',
        '**/src-tauri/**',
      ],
    },
    watch: { ignored: ['**/src-tauri/**', '**/.LLSOAI/**'] },
    host: '127.0.0.1',
  },
  build: {
    target: 'safari16',
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: false,
  },
});
