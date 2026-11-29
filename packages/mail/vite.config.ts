import { configDefaults, defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    // Workers tests run under vitest.workers.config.ts (test:workers).
    exclude: [...configDefaults.exclude, "test/**"],
  },
});
