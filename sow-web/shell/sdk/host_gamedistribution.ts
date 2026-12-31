// GameDistribution host for the Poki bundle, loaded as sdk/portal_host.js before
// the GameDistribution SDK, which reads GD_OPTIONS.
(function () {
    "use strict";

    const AD_START_LIMIT_MS = 10000;
    const AD_END_LIMIT_MS = 180000;
    let currentAd = null;
    // An ad blocker leaves every request unanswered: after one, stop asking.
    let unanswered = false;
    let markReady;
    const ready = new Promise(function (resolve) {
        markReady = resolve;
    });

    window.GD_OPTIONS = {
        gameId: window.SOW_PORTAL_IDS.gameDistributionGameId,
        onEvent(event) {
            switch (event.name) {
                case "SDK_READY":
                    markReady();
                    break;
                case "SDK_GAME_PAUSE":
                    // The SDK also starts ads the game did not ask for.
                    window.SOW_portalMuteGameAudio();
                    if (currentAd) currentAd.started();
                    break;
                case "SDK_REWARDED_WATCH_COMPLETE":
                    if (currentAd) currentAd.earned = true;
                    break;
                case "SDK_GAME_START":
                case "SDK_ERROR":
                    window.SOW_portalUnmuteGameAudio();
                    break;
            }
        },
    };

    // Resolves true only when the SDK reported a completed rewarded video: the
    // showAd promise also settles after a skip, and may never settle at all.
    function showAd(type) {
        if (unanswered || !window.gdsdk || typeof window.gdsdk.showAd !== "function") return Promise.resolve(false);
        return new Promise(function (resolve) {
            const ad = {
                earned: false,
                started() {
                    clearTimeout(limit);
                    limit = setTimeout(finish, AD_END_LIMIT_MS);
                },
            };
            const finish = function () {
                clearTimeout(limit);
                if (currentAd === ad) currentAd = null;
                resolve(ad.earned);
            };
            let limit = setTimeout(function () {
                unanswered = true;
                // Otherwise the ad could still open over the match that starts now.
                try {
                    Promise.resolve(window.gdsdk.cancelAd()).catch(function () {});
                } catch {}
                finish();
            }, AD_START_LIMIT_MS);
            currentAd = ad;
            // The reward event can arrive just after the promise settles.
            const settle = function () {
                setTimeout(finish, 300);
            };
            Promise.resolve(window.gdsdk.showAd(type)).then(settle, settle);
        });
    }

    window.PokiSDK = {
        // GameDistribution requires an ad before the first match.
        preroll: true,
        init() {
            return Promise.race([
                ready,
                new Promise(function (resolve) {
                    setTimeout(resolve, 3000);
                }),
            ]);
        },
        commercialBreak() {
            return showAd("interstitial");
        },
        rewardedBreak() {
            return showAd("rewarded");
        },
    };
})();
