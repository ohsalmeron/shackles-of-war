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

const TOASTS = [
    "captured_building", "tribe_reach_intro", "tribe_return_intro", "city_districts_intro",
    "resource_request_intro", "betrayal_intro", "rankings_intro", "hydrogen_intro",
    "upgrade_all_intro", "mirv_intro", "cross_finish_intro", "era3_intro", "aid_rival",
    "aid_refused", "betrayal_requested_intro", "factory_plus_one_intro", "camp_max_intro",
].map((id) => "deploy_ffa_" + id);

function strings(locale: string) {
    const out = new Map<string, string>();
    for (const line of readFileSync(join(REPO_ROOT, "sow-i18n/strings/" + locale + "/web.toml"), "utf8").split("\n")) {
        const m = /^\s*([\w.]+)\s*=\s*"(.*)"\s*$/.exec(line);
        if (m) out.set("tutorial." + m[1], m[2]);
    }
    return out;
}

describe("1.6.13 tutorial dialog proposal", () => {
    test("17 scenes are non-pausing toasts, the duplicate Ask an Ally is removed, keeps stay dialogue", () => {
        for (const id of TOASTS) {
            const step = byId.get(id)!;
            expect(step, id).toBeDefined();
            expect(step.presentation, id).toBe("toast");
            expect(step.pause_game, id).toBe(false);
        }
        expect(definition.steps.filter((s) => s.presentation === "toast").length).toBe(17);
        expect(byId.has("deploy_ffa_ask_requested_intro")).toBe(false);
        expect(byId.get("br_ask_requested")!.then).toBe("deploy_ffa_ask_requested_menu");
        expect(JSON.stringify(definition)).not.toContain("deploy_ffa_ask_requested_intro");
        const dialogues = definition.steps.filter((s) => s.type === "scene" && s.presentation === "dialogue");
        expect(dialogues.length).toBe(28);
        for (const s of dialogues) expect(s.pause_game, s.id).toBe(true);
        // allies_turn_requested stays blocking: on its branch it is the first traitor warning.
        expect(byId.get("deploy_ffa_allies_turn_requested")!.presentation).toBe("dialogue");
        expect(byId.get("deploy_ffa_allies_turn_offering")!.presentation).toBe("dialogue");
        const report = validate(definition, roster, { skipTranslationCheck: true });
        expect(report.errors).toEqual([]);
    });

    test("a toast does not pause, needs no Continue, and stays readable for its reading time", () => {
        let now = 0;
        const en = strings("en");
        const machine = create(definition, undefined, roster, () => now, { translate: (k: string) => en.get(k) || k });
        machine.jump("deploy_ffa_betrayal_intro", {});
        let view = machine.update({}, {});
        expect(view.step.id).toBe("deploy_ffa_betrayal_intro");
        expect(view.paused).toBe(false);
        const step = byId.get("deploy_ffa_betrayal_intro")!;
        const chars = (en.get(step.title_key!) || "").length + (en.get(step.body_key!) || "").length;
        const expected = Math.max(5000, Math.min(10000, 2000 + chars * 55));
        // 1.6.14: the toast is shown once, then hands off at once; its text stays readable as toastCarry.
        now = 16;
        view = machine.update({}, {});
        expect(view.step.id).toBe("deploy_ffa_betrayal_attack_offering");
        expect(view.toastCarry?.id).toBe("deploy_ffa_betrayal_intro");
        now = expected - 200;
        view = machine.update({}, {});
        expect(view.toastCarry?.id).toBe("deploy_ffa_betrayal_intro");
        now = expected + 50;
        view = machine.update({}, {});
        expect(view.toastCarry).toBeNull();
    });

    test("toast duration scales with the translated text and stays within 5-10 s", () => {
        const measure = (locale: string, id: string) => {
            let now = 0;
            const dict = strings(locale);
            const machine = create(definition, undefined, roster, () => now, { translate: (k: string) => dict.get(k) || k });
            machine.jump(id, {});
            machine.update({}, {});
            machine.update({}, {});
            for (let t = 0; t <= 12000; t += 50) {
                now = t;
                if (!machine.update({}, {}).toastCarry) return t;
            }
            return Infinity;
        };
        const short = measure("en", "deploy_ffa_city_districts_intro");
        const long = measure("es", "deploy_ffa_upgrade_all_intro");
        expect(short).toBeGreaterThanOrEqual(5000);
        expect(long).toBeLessThanOrEqual(10050);
        expect(long).toBeGreaterThan(short);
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
        now = 11000;
        view = machine.update({ captured_building_recovering: true, era_offer_open: false }, {});
        expect(view.step.id).toBe(before);
    });
});
