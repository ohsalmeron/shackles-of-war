import { afterEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const SCRIPT_PATH = join(import.meta.dir, "jest_portals.ts");

describe("Jest portal screenshot provider (implements_screenshot)", () => {
    const savedGlobals: Record<string, unknown> = {};
    const keys = ["window", "document", "Image", "location", "navigator", "localStorage"];

    afterEach(() => {
        for (const k of keys) {
            if (savedGlobals[k] === undefined) {
                delete (globalThis as Record<string, unknown>)[k];
            } else {
                (globalThis as Record<string, unknown>)[k] = savedGlobals[k];
            }
        }
    });

    test("composes a Home screenshot instead of loading splash when canvas is blank and #sow-menu is visible", async () => {
        for (const k of keys) savedGlobals[k] = (globalThis as Record<string, unknown>)[k];

        const imageSources: string[] = [];
        const drawnTexts: string[] = [];

        class FakeImage {
            src = "";
            naturalWidth = 640;
            naturalHeight = 360;
            complete = true;
            onload: (() => void) | null = null;
            onerror: (() => void) | null = null;
            constructor() {
                setTimeout(() => {
                    imageSources.push(this.src);
                    this.onload?.();
                }, 0);
            }
        }

        const makeCtx = () => ({
            createRadialGradient: () => ({ addColorStop() {} }),
            createLinearGradient: () => ({ addColorStop() {} }),
            fillRect() {},
            strokeRect() {},
            beginPath() {},
            moveTo() {},
            lineTo() {},
            arcTo() {},
            arc() {},
            closePath() {},
            stroke() {},
            fill() {},
            save() {},
            restore() {},
            clip() {},
            drawImage() {},
            fillText(text: string) {
                drawnTexts.push(text);
            },
            getImageData: (_x: number, _y: number, w: number, h: number) => ({
                data: new Uint8ClampedArray(w * h * 4), // all zeros => blank WebGPU canvas
            }),
        });

        const fakeMenu = {
            id: "sow-menu",
            hidden: false,
            getAttribute: () => null,
            querySelector: (sel: string) => {
                if (sel.includes("display-name")) return { textContent: "Commander BiZKiT" };
                if (sel.includes("join_matchmaking")) return { textContent: "PLAY BATTLE" };
                return null;
            },
        };

        const fakeGameCanvas = { width: 360, height: 800 };

        const fakeDoc = {
            querySelectorAll: (sel: string) => (sel === "canvas" ? [fakeGameCanvas] : []),
            querySelector: (sel: string) => (sel === "[data-screen-panel]" ? fakeMenu : null),
            getElementById: (id: string) => (id === "sow-menu" ? fakeMenu : null),
            createElement: (tag: string) => {
                if (tag === "canvas") {
                    return {
                        width: 0,
                        height: 0,
                        getContext: () => makeCtx(),
                        toDataURL: () => "data:image/png;base64,HOME_COMPOSED_PNG",
                    };
                }
                return {};
            },
            addEventListener() {},
        };

        const fakeWindow: Record<string, unknown> = {
            innerWidth: 360,
            innerHeight: 800,
            location: { href: "https://jest.com/g/shackles-of-war/", origin: "https://jest.com", search: "" },
            requestAnimationFrame: (cb: () => void) => {
                cb();
                return 1;
            },
            getComputedStyle: () => ({ display: "block", visibility: "visible", fontFamily: "sans-serif" }),
            addEventListener() {},
            setInterval: () => 1,
            clearInterval() {},
        };

        (globalThis as Record<string, unknown>).window = fakeWindow;
        (globalThis as Record<string, unknown>).document = fakeDoc;
        (globalThis as Record<string, unknown>).Image = FakeImage;
        (globalThis as Record<string, unknown>).location = fakeWindow.location;
        (globalThis as Record<string, unknown>).navigator = { userAgent: "test" };
        (globalThis as Record<string, unknown>).localStorage = {
            getItem: () => null,
            setItem() {},
            removeItem() {},
        };

        const code = readFileSync(SCRIPT_PATH, "utf8");
        new Function(code)();

        const capture = fakeWindow.SOW_portalCaptureScreenshot as (() => Promise<string | null>) | undefined;
        expect(typeof capture).toBe("function");
        const result = await capture!();

        expect(result).toBe("data:image/png;base64,HOME_COMPOSED_PNG");
        // Must NEVER load sow-splash-* when the home menu is visible.
        expect(imageSources.some((s) => s.includes("sow-splash"))).toBe(false);
        expect(drawnTexts).toContain("SHACKLES OF WAR");
        expect(drawnTexts).toContain("Commander BiZKiT");
        expect(drawnTexts).toContain("PLAY BATTLE");
    });
});
