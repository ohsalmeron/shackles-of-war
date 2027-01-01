import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const view = readFileSync(join(import.meta.dir, "sow-campaign-view.ts"), "utf8");

describe("1.6.12 panels hide the tutorial only when its target is outside them", () => {
    test("blocking panels are collected, and the guide control is tested for containment", () => {
        expect(view).toContain("function openTutorialBlockingPanels(): HTMLElement[]");
        expect(view).toContain("function guideControlInsidePanels(");
        expect(view).toContain("panel.contains(control)");
        // Placement nudge arrows live in the overlay beside the placement panel.
        expect(view).toContain('panel.closest("#sow-hud-placement-overlay")');
    });

    test("the guard keeps the hand when the step target is inside the open panel", () => {
        const guard = view.indexOf("const blockingPanels = modal ? [] : openTutorialBlockingPanels();");
        expect(guard).toBeGreaterThan(-1);
        const assign = view.indexOf("gesture.hidden = !showGesture && !keepLabelForExit;");
        expect(guard).toBeGreaterThan(assign);
        const tail = view.slice(guard, guard + 500);
        expect(tail).toContain("const guideInsidePanel = guideControlInsidePanels(anchor?.control, blockingPanels, step.guide?.target);");
        expect(tail).toContain("const blockingPanelOpen = blockingPanels.length > 0 && !guideInsidePanel;");
        // Era offer still hides its hand (1.6.11 C).
        expect(tail).toContain("if (eraOfferStep || blockingPanelOpen)");
    });

    test("build and upgrade guides point at controls inside the placement panel and building card", () => {
        const guides = readFileSync(join(import.meta.dir, "campaign/tutorial-guides.ts"), "utf8");
        expect(guides).toContain('#sow-hud-placement-overlay:not(.hidden) #sow-hud-placement-panel');
        expect(guides).toContain('[data-placement-action="confirm"]');
        expect(guides).toContain('"#sow-hud-map-menu.is-building-card "');
        expect(view).toContain('"#sow-hud-placement-overlay:not(.hidden) .sow-hud__placement-panel"');
        expect(view).toContain('".sow-hud__map-menu.is-building-card:not(.hidden):not(.is-closing)"');
    });
});

describe("1.6.12 placement lessons without a control element keep their hand", () => {
    test("build_site and upgrade_structure lessons treat their own panel as containing the target", () => {
        expect(view).toContain('const placementLesson = guideTarget === "build_site" || guideTarget === "upgrade_structure";');
        expect(view).toContain('const upgradeLesson = guideTarget === "upgrade_structure";');
    });
});
