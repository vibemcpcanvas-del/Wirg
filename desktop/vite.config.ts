import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";

const BRIDGE_HOST = "127.0.0.1";
const BRIDGE_PORT = 18420;
const BRIDGE_ORIGIN = `http://${BRIDGE_HOST}:${BRIDGE_PORT}`;

function adaptiveRunnerLoopbackBridge(): Plugin {
  return {
    name: "adaptive-runner-loopback-bridge",
    apply: "serve",
    async configureServer(server) {
      const net = await import("node:net");
      const cp = await import("node:child_process");
      const path = await import("node:path");
      const url = await import("node:url");

      const isPortOpen = () =>
        new Promise<boolean>((resolve) => {
          const sock = net.createConnection({ host: BRIDGE_HOST, port: BRIDGE_PORT });
          sock.once("connect", () => {
            sock.destroy();
            resolve(true);
          });
          sock.once("error", () => {
            sock.destroy();
            resolve(false);
          });
        });

      if (await isPortOpen()) {
        return;
      }

      const here = path.dirname(url.fileURLToPath(import.meta.url));
      const repoRoot = path.resolve(here, "..");
      const child = cp.spawn(
        "python3",
        ["-m", "adaptive_runner.http_bridge", "--host", BRIDGE_HOST, "--port", String(BRIDGE_PORT), "--workspace", repoRoot],
        {
          cwd: repoRoot,
          stdio: "ignore",
        }
      );
      child.on("error", () => {});

      const stopChild = () => {
        if (!child.killed) {
          child.kill("SIGTERM");
        }
      };
      server.httpServer?.once("close", stopChild);

      for (let i = 0; i < 25; i++) {
        if (await isPortOpen()) break;
        await new Promise((r) => setTimeout(r, 80));
      }
    },
  };
}

export default defineConfig({
  plugins: [react(), adaptiveRunnerLoopbackBridge()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    proxy: {
      "/api": {
        target: BRIDGE_ORIGIN,
        changeOrigin: false,
      },
      "/v1": {
        target: BRIDGE_ORIGIN,
        changeOrigin: false,
      },
    },
  },
});
