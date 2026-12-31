import { defineConfig } from "@playwright/test";
import { existsSync } from "node:fs";

const baseURL = process.env.SOW_TEST_URL || "https://ptr.shacklesofwar.com";
const systemChromium =
    process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH ||
    ["/usr/bin/chromium", "/usr/bin/google-chrome-stable", "/usr/bin/google-chrome"].find((p) =>
        existsSync(p),
    );

export default defineConfig({
    testDir: ".",
    testMatch: /.*\.pw\.ts/,
    outputDir: "/tmp/sow-playwright-results",
    timeout: Number(process.env.SOW_SOAK_MINUTES || 0) > 0 ? 15 * 60 * 1000 : 90_000,
    retries: 0,
    use: {
        baseURL,
        trace: "retain-on-failure",
        screenshot: "only-on-failure",
        launchOptions: {
            ...(systemChromium ? { executablePath: systemChromium } : {}),
            args: [
                "--enable-unsafe-webgpu",
                "--enable-features=Vulkan",
                "--use-gl=angle",
                "--use-angle=swiftshader",
            ],
        },
    },
    projects: [
        {
            name: "mobile-touch",
            use: {
                viewport: { width: 360, height: 800 },
                hasTouch: true,
                isMobile: true,
                userAgent:
                    "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
            },
        },
        {
            name: "desktop",
            use: {
                viewport: { width: 1280, height: 800 },
                hasTouch: false,
                isMobile: false,
            },
        },
    ],
});
