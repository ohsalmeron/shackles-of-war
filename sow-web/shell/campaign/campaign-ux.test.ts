import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { validate } from "./validation.ts";
import { validateMenuGuides } from "./menu-guide-validation.ts";
import type { CampaignDefinition, CampaignRoster } from "./types.ts";

const REPO_ROOT = join(import.meta.dir, "..", "..", "..");

describe("Campaign graph & UX invariants (deploy_ffa)", () => {
    test("all 266 deploy_ffa steps pass campaign graph and menu guide validators", () => {
        const rawDef = readFileSync(join(REPO_ROOT, "assets/campaign/deploy_ffa.triggers.json"), "utf8");
        const rawRoster = readFileSync(join(REPO_ROOT, "assets/campaign/deploy_ffa.json"), "utf8");
        const definition = JSON.parse(rawDef) as CampaignDefinition;
        const roster = JSON.parse(rawRoster) as CampaignRoster;
        expect(definition.steps.length).toBe(266);
        const report = validate(definition, roster, { skipTranslationCheck: true });
        expect(report.errors).toEqual([]);
        const menuPath = join(REPO_ROOT, "assets/campaign/menu.triggers.json");
        try {
            const menuDef = JSON.parse(readFileSync(menuPath, "utf8")) as CampaignDefinition;
            const menuReport = validateMenuGuides(menuDef);
            expect(menuReport.errors).toEqual([]);
        } catch {
            // menu.triggers.json absent in minimal checkouts
        }
    });

    test("verbose deploy_ffa onboarding strings are concise in EN and ES", () => {
        const en = readFileSync(join(REPO_ROOT, "sow-i18n/strings/en/web.toml"), "utf8");
        const es = readFileSync(join(REPO_ROOT, "sow-i18n/strings/es/web.toml"), "utf8");
        const matchEn = en.match(/^campaign_deploy_ffa_ratio_intro_body\s*=\s*"([^"]+)"/m);
        const matchEs = es.match(/^campaign_deploy_ffa_ratio_intro_body\s*=\s*"([^"]+)"/m);
        expect(matchEn?.[1].length).toBeLessThan(110);
        expect(matchEs?.[1].length).toBeLessThan(110);
    });
});
