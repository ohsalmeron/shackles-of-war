// Facebook Instant Games host for the Poki bundle, loaded as sdk/portal_host.js
// before fbinstant.8.0.js.
(function () {
    "use strict";

    const ids = window.SOW_PORTAL_IDS;
    const SAVE_KEY = "sow_save";
    const SAVED_KEYS = ["sow_account_id", "sow_account_secret", "sow_player_progress"];
    const AD_RETRY_MS = 60000;
    let connecting = null;
    let connected = false;
    let booting = true;
    let lastSave = "";
    let interstitial = null;
    let rewarded = null;

    function readSave() {
        const save = {};
        SAVED_KEYS.forEach(function (key) {
            try {
                save[key] = window.localStorage.getItem(key);
            } catch {
                save[key] = null;
            }
        });
        return JSON.stringify(save);
    }

    // The game runs in a cross-site frame whose localStorage may be cleared, so the
    // anonymous account also lives in the player's Facebook save.
    async function restoreSave() {
        const stored = (await FBInstant.player.getDataAsync([SAVE_KEY]))[SAVE_KEY];
        const save = typeof stored === "string" ? JSON.parse(stored) : null;
        if (save) {
            SAVED_KEYS.forEach(function (key) {
                if (typeof save[key] === "string") window.localStorage.setItem(key, save[key]);
            });
        }
        lastSave = readSave();
        window.SOW_refreshPortalFlags();
        setInterval(storeSave, 10000);
        document.addEventListener("visibilitychange", storeSave);
    }

    function storeSave() {
        const save = readSave();
        if (save === lastSave) return;
        lastSave = save;
        FBInstant.player.setDataAsync({ [SAVE_KEY]: save }).catch(function () {
            lastSave = "";
        });
    }

    async function connect() {
        await FBInstant.initializeAsync();
        connected = true;
        FBInstant.setLoadingProgress(20);
        FBInstant.onPause(function () {
            window.SOW_portalMuteGameAudio();
        });
        FBInstant.onResume(function () {
            window.SOW_portalUnmuteGameAudio();
        });
        // Once the game has booted with its own account, the save must not be swapped under it.
        if (!booting) return;
        try {
            await restoreSave();
        } catch (error) {
            console.warn("Facebook save unavailable:", error);
        }
        FBInstant.setLoadingProgress(40);
    }

    async function loadInterstitial() {
        if (!ids.facebookInterstitialId) return;
        try {
            const ad = await FBInstant.getInterstitialAdAsync(ids.facebookInterstitialId);
            await ad.loadAsync();
            interstitial = ad;
        } catch {
            setTimeout(loadInterstitial, AD_RETRY_MS);
        }
    }

    async function loadRewarded() {
        if (!ids.facebookRewardedId) return;
        try {
            const ad = await FBInstant.getRewardedVideoAsync(ids.facebookRewardedId);
            await ad.loadAsync();
            rewarded = ad;
        } catch {
            setTimeout(loadRewarded, AD_RETRY_MS);
        }
    }

    window.PokiSDK = {
        async init() {
            if (typeof FBInstant === "undefined") return;
            connecting = connect();
            // Outside Facebook the connection never settles.
            await Promise.race([
                connecting,
                new Promise(function (resolve) {
                    setTimeout(resolve, 15000);
                }),
            ]);
            booting = false;
        },
        async gameLoadingFinished() {
            if (!connecting) return;
            // Facebook keeps its loading screen up until startGameAsync, even when it connects late.
            await connecting;
            FBInstant.setLoadingProgress(100);
            await FBInstant.startGameAsync();
            loadInterstitial();
            loadRewarded();
        },
        async commercialBreak() {
            const ad = interstitial;
            if (!ad) return;
            interstitial = null;
            try {
                await ad.showAsync();
            } finally {
                loadInterstitial();
            }
        },
        // The menu offers the reward only while this method exists.
        get rewardedBreak() {
            const ad = rewarded;
            if (!ad) return undefined;
            return async function () {
                rewarded = null;
                try {
                    // Rejects when the player closes the video early.
                    await ad.showAsync();
                    return true;
                } finally {
                    loadRewarded();
                }
            };
        },
        openExternalLink(url) {
            if (connected) FBInstant.openExternalLinkAsync(url).catch(function () {});
        },
    };
})();
