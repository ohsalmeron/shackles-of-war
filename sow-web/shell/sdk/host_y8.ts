// Y8 host for the Poki bundle, loaded as sdk/portal_host.js. y8.min.js loads async.
(function () {
    "use strict";

    // A break holds the Play button, so it waits less than a video the player asked for.
    const BREAK_START_LIMIT_MS = 5000;
    // The SDK gives up on an ad after 15 s.
    const REWARD_START_LIMIT_MS = 16000;
    const ids = window.SOW_PORTAL_IDS;
    let sdk = null;
    // An ad blocker leaves every request unanswered: after one, stop asking.
    let unanswered = false;

    window.addEventListener(
        "y8sdk.ready",
        function () {
            sdk = window.y8.sdk();
            sdk.init(
                { appId: ids.y8AppId, autoLogin: false },
                { gameId: ids.y8GameId, preloadAdBreaks: "on", sound: "on" },
            ).catch(function (error) {
                console.warn("Y8 SDK init failed:", error);
            });
        },
        { once: true },
    );

    // Y8 requires silence while the game is not focused.
    window.addEventListener("blur", function () {
        window.SOW_portalMuteGameAudio();
    });
    window.addEventListener("focus", function () {
        window.SOW_portalUnmuteGameAudio();
    });

    function showAd(options, startLimitMs) {
        if (!sdk || unanswered) return Promise.resolve(false);
        return new Promise(function (resolve) {
            let earned = false;
            let finished = false;
            const finish = function () {
                finished = true;
                clearTimeout(limit);
                resolve(earned);
            };
            const limit = setTimeout(function () {
                unanswered = true;
                finish();
            }, startLimitMs);
            const request = {
                ...options,
                beforeAd() {
                    clearTimeout(limit);
                },
                adBreakDone: finish,
            };
            if (options.type === "reward") {
                request.beforeReward = function (show) {
                    if (!finished) show();
                };
                request.adViewed = function () {
                    earned = true;
                };
                request.adDismissed = function () {};
            }
            sdk.showAd(request).catch(finish);
        });
    }

    window.PokiSDK = {
        init() {
            // The async script may have loaded, and announced itself, before this file.
            if (window.y8 && window.y8.emitReadyEvent) window.y8.emitReadyEvent();
        },
        commercialBreak() {
            return showAd({ type: "next", name: "next-match" }, BREAK_START_LIMIT_MS);
        },
        rewardedBreak() {
            return showAd({ type: "reward", name: "reward" }, REWARD_START_LIMIT_MS);
        },
    };
})();
