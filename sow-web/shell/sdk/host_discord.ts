// Discord Activity host for the Poki bundle, loaded as sdk/portal_host.js.
// It speaks the frame protocol of @discord/embedded-app-sdk 2.5.0. Discord has
// no ads, so there is no commercialBreak or rewardedBreak.
(function () {
    "use strict";

    const HANDSHAKE = 0;
    const FRAME = 1;
    const DISCORD_ORIGINS = [
        "https://discord.com",
        "https://discordapp.com",
        "https://ptb.discord.com",
        "https://ptb.discordapp.com",
        "https://canary.discord.com",
        "https://canary.discordapp.com",
        "https://pax.discord.com",
        window.location.origin,
        "null",
    ];
    const ids = window.SOW_PORTAL_IDS;
    const params = new URLSearchParams(window.location.search);
    const frameId = params.get("frame_id");
    const parentWindow = window.parent.opener || window.parent;
    const parentOrigin = document.referrer || "*";

    // Discord only lets the page talk to its own proxy. The page already names that
    // host, but the server hands out absolute match addresses.
    if (frameId) {
        const NativeWebSocket = window.WebSocket;
        window.WebSocket = class extends NativeWebSocket {
            constructor(address, protocols) {
                const url = new URL(address, window.location.href);
                if (url.host === ids.gameHost) url.host = window.location.host;
                super(url.href, protocols);
            }
        };
    }

    window.PokiSDK = {
        init() {
            if (!frameId) return Promise.resolve();
            return new Promise(function (resolve) {
                const timeout = setTimeout(resolve, 5000);
                window.addEventListener("message", function (event) {
                    if (!DISCORD_ORIGINS.includes(event.origin) || !Array.isArray(event.data)) return;
                    const [opcode, message] = event.data;
                    if (opcode !== FRAME || !message || message.evt !== "READY") return;
                    clearTimeout(timeout);
                    resolve(undefined);
                });
                parentWindow.postMessage(
                    [
                        HANDSHAKE,
                        { v: 1, encoding: "json", client_id: ids.discordAppId, frame_id: frameId },
                    ],
                    parentOrigin,
                );
            });
        },
        openExternalLink(url) {
            parentWindow.postMessage(
                [FRAME, { cmd: "OPEN_EXTERNAL_LINK", args: { url }, nonce: crypto.randomUUID() }],
                parentOrigin,
            );
        },
    };
})();
