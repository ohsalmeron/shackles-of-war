import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { create } from "./campaign/runtime.ts";
import type { CampaignDefinition, CampaignRoster } from "./campaign/types.ts";

const REPO_ROOT = join(import.meta.dir, "..", "..");
const definition = JSON.parse(
    readFileSync(join(REPO_ROOT, "assets/campaign/deploy_ffa.triggers.json"), "utf8"),
) as CampaignDefinition;
const roster = JSON.parse(readFileSync(join(REPO_ROOT, "assets/campaign/deploy_ffa.json"), "utf8")) as CampaignRoster;
const byId = new Map(definition.steps.map((s) => [s.id, s]));
const en = new Map<string, string>();
for (const line of readFileSync(join(REPO_ROOT, "sow-i18n/strings/en/web.toml"), "utf8").split("\n")) {
    const m = /^\s*([\w.]+)\s*=\s*"(.*)"\s*$/.exec(line);
    if (m) en.set("tutorial." + m[1], m[2]);
}
const machineAt = (clock: () => number) =>
    create(definition, undefined, roster, clock, { translate: (k: string) => en.get(k) || k });

describe("1.6.14 tutorial panel and toast pacing", () => {
    test("the top-anchored ratio dialog releases the bottom edge against the host modal rules", () => {
        const css = readFileSync(join(REPO_ROOT, "sow-web/shell/main_menu.tutorial.css"), "utf8");
        const rule = /\.sow-story\.has-host\.is-modal \.sow-story__dialog\.is-top-anchored\s*\{([^}]*)\}/.exec(css);
        expect(rule).not.toBeNull();
        expect(rule![1]).toMatch(/bottom:\s*auto/);
        expect(rule![1]).toMatch(/top:\s*max\(16px/);
        // The competing rule really does set bottom on the host modal dialog.
        expect(/\.sow-story\.has-host\.is-modal \.sow-story__dialog\s*\{[^}]*bottom:/.test(css)).toBe(true);
    });

    test("ratio_intro is the dialog right before the attack-ratio step and is top-anchored", () => {
        expect(byId.get("deploy_ffa_ratio_intro")!.next).toBe("deploy_ffa_ratio");
        const view = readFileSync(join(REPO_ROOT, "sow-web/shell/sow-campaign-view.ts"), "utf8");
        expect(view).toContain('dialog.classList.toggle("is-top-anchored", topAnchoredDialog)');
        expect(view).toMatch(/ratio_intro\|attack_ratio/);
    });

    for (const [toast, next] of [
        ["deploy_ffa_betrayal_intro", "deploy_ffa_betrayal_attack_offering"],
        ["deploy_ffa_betrayal_requested_intro", "deploy_ffa_betrayal_requested_attack"],
        ["deploy_ffa_resource_request_intro", "deploy_ffa_inbox_open"],
        ["deploy_ffa_aid_rival", "deploy_ffa_aid_rival_hunt"],
        ["deploy_ffa_aid_refused", "deploy_ffa_aid_refused_hunt"],
    ]) {
        test(toast + " is shown once, then " + next + " starts at once while the toast text carries on", () => {
            let now = 0;
            const m = machineAt(() => now);
            m.jump(toast, {});
            let v = m.update({}, {});
            expect(v.step.id).toBe(toast);
            expect(v.paused).toBe(false);
            expect(v.holding).toBe(false);
            now = 16;
            v = m.update({}, {});
            expect(v.step.id).toBe(next);
            expect(v.holding).toBe(false);
            expect(v.toastCarry?.id).toBe(toast);
            now = 4900;
            expect(m.update({}, {}).toastCarry?.id).toBe(toast);
            now = 10100;
            expect(m.update({}, {}).toastCarry).toBeNull();
        });
    }

    test("aid_rival and aid_refused keep their assault-on-enter on the toast step that is shown", () => {
        for (const id of ["deploy_ffa_aid_rival", "deploy_ffa_aid_refused"]) {
            let now = 0;
            const m = machineAt(() => now);
            m.jump(id, {});
            const v = m.update({}, {});
            expect(v.step.id).toBe(id);
            expect(v.step.campaign_assault_on_enter).toBeDefined();
        }
    });

    test("the captured_building interrupt toast returns to the interrupted step right after being shown", () => {
        let now = 0;
        const m = machineAt(() => now);
        m.jump("deploy_ffa_tribe_conquer", {});
        m.update({}, {});
        let v = m.update({ captured_building_recovering: true, era_offer_open: false }, {});
        expect(v.step.id).toBe("deploy_ffa_captured_building");
        now = 16;
        v = m.update({ captured_building_recovering: true, era_offer_open: false }, {});
        expect(v.step.id).not.toBe("deploy_ffa_captured_building");
        expect(v.toastCarry?.id).toBe("deploy_ffa_captured_building");
    });

    test("a carried toast yields to the current step's own line and never covers the hand or objective", () => {
        const view = readFileSync(join(REPO_ROOT, "sow-web/shell/sow-campaign-view.ts"), "utf8");
        expect(view).toContain("const carryShown = Boolean(carryText && !rawCalloutText");
        expect(view).toContain("if (hits(gesture) || hits(gestureLabel) || hits(objective)) hostCallout.hidden = true;");
    });
});
