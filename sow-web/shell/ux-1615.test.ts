import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { validate } from "./campaign/validation.ts";
import type { CampaignDefinition, CampaignRoster } from "./campaign/types.ts";

const REPO_ROOT = join(import.meta.dir, "..", "..");
const definition = JSON.parse(
    readFileSync(join(REPO_ROOT, "assets/campaign/deploy_ffa.triggers.json"), "utf8"),
) as CampaignDefinition;
const roster = JSON.parse(readFileSync(join(REPO_ROOT, "assets/campaign/deploy_ffa.json"), "utf8")) as CampaignRoster;
const byId = new Map(definition.steps.map((s) => [s.id, s]));

const REMOVED_AND_CONVERTED = [
    "tribe_reach_intro", "city_districts_intro", "resource_request_intro",
    "betrayal_requested_intro", "rankings_intro", "hydrogen_intro", "mirv_intro",
    "cross_finish_intro", "era3_intro", "factory_plus_one_intro", "camp_max_intro",
    "tribe_eaten", "camera_intro", "ratio_intro", "city_intro", "tower_intro",
    "era2_intro", "farm_intro", "factory_intro", "trading_intro", "camp_school_intro",
    "ask_intro", "offer_intro", "coast_city_intro", "naval_intro", "warship_intro",
    "warship_orders_intro", "nuclear_era_intro", "nuclear_camp_intro",
    "automator_basics_intro", "boat_intro", "cross_menu_intro", "automator_intro",
    "betrayal_intro", "upgrade_all_intro", "aid_rival", "aid_refused",
].map((id) => "deploy_ffa_" + id);

const PAUSING_DIALOGS = [
    "deploy_ffa_intro",
    "deploy_ffa_allies_turn_offering",
    "deploy_ffa_allies_turn_requested",
    "deploy_ffa_atom_intro",
    "deploy_ffa_nuke_warning",
    "deploy_ffa_dominate_intro",
];

describe("1.6.15 full dialog inventory cut", () => {
    test("exactly 6 pausing scene dialogs remain and all 37 removed/converted steps are gone", () => {
        const pausing = definition.steps
            .filter((s) => s.type === "scene" && s.pause_game === true)
            .map((s) => s.id);
        expect(pausing.sort()).toEqual([...PAUSING_DIALOGS].sort());
        expect(pausing.length).toBe(6);

        const raw = JSON.stringify(definition);
        for (const id of REMOVED_AND_CONVERTED) {
            expect(byId.has(id), id).toBe(false);
            expect(raw.includes('"' + id + '"'), id + " still referenced").toBe(false);
        }

        const report = validate(definition, roster, { skipTranslationCheck: true });
        expect(report.errors).toEqual([]);
        expect(report.warnings ?? []).toEqual([]);
    });

    test("side effects from converted steps are preserved on their successors", () => {
        expect(byId.get("deploy_ffa_city_place")?.grant_gold_on_enter).toBe(200);
        expect(byId.get("deploy_ffa_factory_place")?.grant_gold_on_enter).toBe(200);
        expect(byId.get("deploy_ffa_aid_rival_hunt")?.campaign_assault_on_enter?.attacker_faction_id).toBe("offering_ally");
        expect(byId.get("deploy_ffa_aid_refused_hunt")?.campaign_assault_on_enter?.attacker_faction_id).toBe("requested_ally");
        expect(byId.get("deploy_ffa_upgrade_all_tap")?.unlocks?.buildings?.City).toBe(7);
        expect(byId.get("deploy_ffa_upgrade_all_select")?.unlocks?.buildings?.City).toBe(7);
    });

    test("all 15 locales define the new hint keys without English leftovers", () => {
        const stringsDir = join(REPO_ROOT, "sow-i18n/strings");
        const locales = readdirSync(stringsDir).filter((d) => statSync(join(stringsDir, d)).isDirectory());
        expect(locales.length).toBe(15);
        const en = readFileSync(join(stringsDir, "en/web.toml"), "utf8");
        const getVal = (txt: string, key: string) => {
            const m = new RegExp("^" + key + '\\s*=\\s*"(.*)"', "m").exec(txt);
            return m?.[1] ?? null;
        };
        const keys = [
            "campaign_deploy_ffa_era2_select_hint",
            "campaign_deploy_ffa_era2_upgrade_hint",
            "campaign_deploy_ffa_nuclear_era_select_hint",
            "campaign_deploy_ffa_nuclear_era_upgrade_hint",
            "campaign_deploy_ffa_boat_cross_hint",
            "campaign_deploy_ffa_upgrade_all_select_hint",
            "campaign_deploy_ffa_ratio_hint",
            "campaign_deploy_ffa_aid_hunt_hint",
        ];
        for (const loc of locales) {
            const txt = readFileSync(join(stringsDir, loc, "web.toml"), "utf8");
            for (const k of keys) {
                const v = getVal(txt, k);
                expect(v, loc + "." + k).not.toBeNull();
                if (loc !== "en") expect(v, loc + "." + k + " copied EN").not.toBe(getVal(en, k));
            }
        }
    });
});
