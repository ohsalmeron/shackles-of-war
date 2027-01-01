import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { create } from "./campaign/runtime.ts";
import { validate } from "./campaign/validation.ts";
import type { CampaignDefinition, CampaignRoster } from "./campaign/types.ts";

const REPO_ROOT = join(import.meta.dir, "..", "..");
const definition = JSON.parse(
    readFileSync(join(REPO_ROOT, "assets/campaign/deploy_ffa.triggers.json"), "utf8"),
) as CampaignDefinition;
const roster = JSON.parse(readFileSync(join(REPO_ROOT, "assets/campaign/deploy_ffa.json"), "utf8")) as CampaignRoster;
const byId = new Map(definition.steps.map((s) => [s.id, s]));

const TOASTS = ["captured_building", "tribe_return_intro"].map((id) => "deploy_ffa_" + id);

function strings(locale: string) {
    const out = new Map<string, string>();
    for (const line of readFileSync(join(REPO_ROOT, "sow-i18n/strings/" + locale + "/web.toml"), "utf8").split("\n")) {
        const m = /^\s*([\w.]+)\s*=\s*"(.*)"\s*$/.exec(line);
        if (m) out.set("tutorial." + m[1], m[2]);
    }
    return out;
}

describe("1.6.13/1.6.15 tutorial toast mechanics", () => {
    test("remaining toasts are non-pausing and validation has zero errors", () => {
        for (const id of TOASTS) {
            const step = byId.get(id)!;
            expect(step, id).toBeDefined();
            expect(step.presentation, id).toBe("toast");
            expect(step.pause_game, id).toBe(false);
        }
        expect(definition.steps.filter((s) => s.presentation === "toast").length).toBe(TOASTS.length);
        expect(byId.has("deploy_ffa_ask_requested_intro")).toBe(false);
        expect(byId.get("br_ask_requested")!.then).toBe("deploy_ffa_ask_requested_menu");
        const report = validate(definition, roster, { skipTranslationCheck: true });
        expect(report.errors).toEqual([]);
    });

    test("a toast does not pause, needs no Continue, and stays readable as toastCarry for its reading time", () => {
        let now = 0;
        const en = strings("en");
        const machine = create(definition, undefined, roster, () => now, { translate: (k: string) => en.get(k) || k });
        machine.jump("deploy_ffa_tribe_return_intro", { tribe_bordering: true });
        let view = machine.update({ tribe_bordering: true }, {});
        expect(view.step.id).toBe("deploy_ffa_tribe_return_intro");
        expect(view.paused).toBe(false);
        const step = byId.get("deploy_ffa_tribe_return_intro")!;
        const chars = (en.get(step.title_key!) || "").length + (en.get(step.body_key!) || "").length;
        const expected = Math.max(5000, Math.min(10000, 2000 + chars * 55));
        now = 16;
        view = machine.update({ tribe_bordering: true }, {});
        expect(view.step.id).toBe("deploy_ffa_tribe_hunt");
        expect(view.toastCarry?.id).toBe("deploy_ffa_tribe_return_intro");
        now = expected - 200;
        view = machine.update({ tribe_bordering: true }, {});
        expect(view.toastCarry?.id).toBe("deploy_ffa_tribe_return_intro");
        now = expected + 50;
        view = machine.update({ tribe_bordering: true }, {});
        expect(view.toastCarry).toBeNull();
    });

    test("toast duration stays within 5-10 s", () => {
        const measure = (locale: string, id: string) => {
            let now = 0;
            const dict = strings(locale);
            const machine = create(definition, undefined, roster, () => now, { translate: (k: string) => dict.get(k) || k });
            machine.jump(id, { tribe_bordering: true });
            machine.update({ tribe_bordering: true }, {});
            machine.update({ tribe_bordering: true }, {});
            for (let t = 0; t <= 12000; t += 50) {
                now = t;
                if (!machine.update({ tribe_bordering: true }, {}).toastCarry) return t;
            }
            return Infinity;
        };
        const enMs = measure("en", "deploy_ffa_tribe_return_intro");
        const esMs = measure("es", "deploy_ffa_tribe_return_intro");
        expect(enMs).toBeGreaterThanOrEqual(5000);
        expect(esMs).toBeLessThanOrEqual(10050);
    });

    test("the captured_building interrupt toast returns to the interrupted step by itself", () => {
        let now = 0;
        const en = strings("en");
        const machine = create(definition, undefined, roster, () => now, { translate: (k: string) => en.get(k) || k });
        machine.jump("deploy_ffa_tribe_conquer", {});
        let view = machine.update({}, {});
        const before = view.step.id;
        view = machine.update({ captured_building_recovering: true, era_offer_open: false }, {});
        expect(view.step.id).toBe("deploy_ffa_captured_building");
        expect(view.paused).toBe(false);
        now = 16;
        view = machine.update({ captured_building_recovering: true, era_offer_open: false }, {});
        expect(view.step.id).toBe(before);
    });
});
