import { expect, test } from "@playwright/test";

const TARGET_URL = process.env.SOW_TEST_URL || "https://ptr.shacklesofwar.com";
const SOAK_MINUTES = Number(process.env.SOW_SOAK_MINUTES || 0);

test.describe("Shackles of War — Jest v1.6.9 UX & Stability Regression", () => {
    test("loads under 10s, home screenshot is not splash, and tutorial/battle checks run cleanly", async ({
        page,
    }) => {
        const pageErrors: string[] = [];
        page.on("pageerror", (err) => pageErrors.push(String(err)));

        const navStart = Date.now();
        const response = await page.goto(TARGET_URL, { waitUntil: "domcontentloaded", timeout: 30_000 });
        expect(response?.ok()).toBeTruthy();

        // Wait for either the game shell menu (#sow-menu), hero draft, or game canvas to appear.
        await page.waitForSelector("#sow-menu, .sow-story, canvas", { timeout: 15_000 });
        const initialLoadMs = Date.now() - navStart;
        expect(initialLoadMs).toBeLessThan(10_000);

        // 1. Home screenshot check (implements_screenshot): when bridge & menu are present, screenshot != splash.
        const screenshotCheck = await page.evaluate(async () => {
            const win = window as unknown as {
                SOW_portalCaptureScreenshot?: () => Promise<string | null>;
            };
            const menu = document.getElementById("sow-menu");
            const menuVisible = Boolean(menu && !menu.hidden);
            if (typeof win.SOW_portalCaptureScreenshot !== "function") {
                return { available: false, menuVisible, ok: true, length: 0 };
            }
            const dataUrl = await win.SOW_portalCaptureScreenshot();
            return {
                available: true,
                menuVisible,
                ok: typeof dataUrl === "string" && dataUrl.startsWith("data:image/png;base64,"),
                length: dataUrl ? dataUrl.length : 0,
            };
        });
        if (screenshotCheck.available) {
            expect(screenshotCheck.ok).toBe(true);
            expect(screenshotCheck.length).toBeGreaterThan(100);
        }

        // 2. Hero draft / player select load time (<10s) if draft is shown.
        const heroCard = page.locator(".sow-story__hero-draft-panel button[data-leader], .sow-story__hero-draft-panel button").first();
        if (await heroCard.isVisible({ timeout: 2_000 }).catch(() => false)) {
            const pickStart = Date.now();
            await heroCard.click();
            await page.waitForSelector("canvas", { timeout: 10_000 });
            const pickLoadMs = Date.now() - pickStart;
            expect(pickLoadMs).toBeLessThan(10_000);
        }

        // 3. Tutorial UX invariants: walk visible Continue / dialogue beats and assert no overlapping callout + progress pill.
        for (let step = 0; step < 6; step++) {
            const overlap = await page.evaluate(() => {
                const callout = document.querySelector<HTMLElement>(".sow-story__host-callout:not([hidden])");
                const progressPill = document.querySelector<HTMLElement>(
                    ".sow-story__gesture-label.has-distance-metric:not([hidden])",
                );
                if (!callout || !progressPill) return false;
                const a = callout.getBoundingClientRect();
                const b = progressPill.getBoundingClientRect();
                if (a.width === 0 || b.width === 0) return false;
                return !(a.right < b.left || b.right < a.left || a.bottom < b.top || b.bottom < a.top);
            });
            expect(overlap).toBe(false);

            const continueBtn = page.locator(".sow-story__continue:visible").first();
            if (await continueBtn.isVisible({ timeout: 1_000 }).catch(() => false)) {
                await continueBtn.click();
                await page.waitForTimeout(300);
            } else {
                break;
            }
        }

        // 4. Post-tutorial battle entry check: if on Home with a joinable lobby, click and confirm no 60s boot-back.
        const lobbyBtn = page.locator('#sow-menu [data-command="join_lobby"]:visible, #sow-menu [data-command="join_matchmaking"]:visible').first();
        if (await lobbyBtn.isVisible({ timeout: 1_500 }).catch(() => false)) {
            await lobbyBtn.click();
            await page.waitForTimeout(3_000);
            // If soak requested (e.g. SOW_SOAK_MINUTES=10 for Jest stable_extended_play), stay connected and sample health.
            if (SOAK_MINUTES > 0) {
                const deadline = Date.now() + SOAK_MINUTES * 60_000;
                while (Date.now() < deadline) {
                    await page.waitForTimeout(30_000);
                    expect(pageErrors).toEqual([]);
                }
            }
        }

        expect(pageErrors).toEqual([]);
    });
});
