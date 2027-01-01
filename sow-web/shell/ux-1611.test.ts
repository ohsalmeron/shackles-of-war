import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const SHELL = import.meta.dir;
const read = (name: string) => readFileSync(join(SHELL, name), "utf8");

describe("1.6.11 boot splash order and hero draft background", () => {
    test("splash art is preloaded from the head, per orientation, at high priority", () => {
        const html = read("index.html.template");
        const head = html.slice(0, html.indexOf("</head>"));
        const mobile = head.indexOf('rel="preload" href="__ASSETS_UI_BASE__sow-splash-mobile.webp');
        const desktop = head.indexOf('rel="preload" href="__ASSETS_UI_BASE__sow-splash-desktop.webp');
        expect(mobile).toBeGreaterThan(-1);
        expect(desktop).toBeGreaterThan(-1);
        expect(head.slice(mobile, mobile + 220)).toContain('media="(max-width: 599px)"');
        expect(head.slice(mobile, mobile + 220)).toContain('fetchpriority="high"');
        expect(head.slice(desktop, desktop + 220)).toContain('media="(min-width: 600px)"');
        expect(head.slice(desktop, desktop + 220)).toContain('fetchpriority="high"');
        // Preloads must precede the inline CSS so the request starts before the document finishes.
        expect(mobile).toBeLessThan(html.indexOf('<picture class="splash-picture">'));
    });

    test("hero draft keeps the boot splash painted behind a translucent backdrop", () => {
        const loader = read("loader.ts");
        const hide = loader.slice(loader.indexOf("function hideBehindDraft()"));
        const body = hide.slice(0, hide.indexOf("function revealLoader"));
        expect(body).toContain('root.classList.add("is-behind-draft")');
        expect(body).toContain('root.style.opacity = "1"');
        expect(body).toContain('root.style.visibility = "visible"');
        expect(body).not.toContain('root.style.visibility = "hidden"');

        const css = read("main_menu.tutorial.css");
        const rule = css.slice(css.indexOf(".sow-story__hero-draft-backdrop::before"));
        const block = rule.slice(0, rule.indexOf("}"));
        expect(block).toContain("rgb(6 7 11 / 58%)");
        expect(block).not.toContain("#06070b");
    });

    test("hero loader does not clear the splash before the hero art is decoded", () => {
        const loader = read("loader.ts");
        const fn = loader.slice(loader.indexOf("function showHeroLoader("));
        const body = fn.slice(0, fn.indexOf("function releaseHeroLoader"));
        expect(body).toContain("if (art?.ready) mountLoaderArt(art);");
        expect(body).not.toContain("mountLoaderArt(art?.ready ? art : null)");
    });
});

describe("1.6.11 tutorial hand never covers HUD panels or Era offer cards", () => {
    test("open War Council, sheets, dialogs and building panel hide hand, bubble and objective", () => {
        const view = read("sow-campaign-view.ts");
        for (const sel of [
            ".sow-era:not(.hidden):not(.is-closing)",
            ".sow-hud__sheet:not(.hidden):not(.is-closing)",
            ".sow-hud__dialog:not(.hidden):not(.is-closing)",
            "#sow-hud-placement-overlay:not(.hidden) .sow-hud__placement-panel",
        ]) {
            expect(view).toContain(sel);
        }
        const assign = view.indexOf("gesture.hidden = !showGesture && !keepLabelForExit;");
        const guard = view.indexOf("if (eraOfferStep || blockingPanelOpen)");
        expect(assign).toBeGreaterThan(-1);
        // The guard runs after the normal gesture visibility assignment, so it cannot be overwritten.
        expect(guard).toBeGreaterThan(assign);
        const tail = view.slice(guard, guard + 400);
        expect(tail).toContain("gesture.hidden = true");
        expect(tail).toContain("hostCallout.hidden = true");
        expect(tail).toContain("objective.hidden = true");
    });

    test("Era offer hides the tutorial hand and highlights the default card with a glow", () => {
        const view = read("sow-campaign-view.ts");
        expect(view).toContain('const eraOfferStep = step.guide?.target === "era_offer_card";');
        const css = read("main_menu.hud.css");
        expect(css).toContain(".sow-era:not(.hidden) .sow-era__card.is-safe:not(.is-chosen)");
    });
});
