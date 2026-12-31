// Steam in the shape of the Jest SDK. The Steam build is the Jest bundle with this file in place of
// Jest's script, so the gem shop, sign-in prompts and delivery are the ones Jest uses. Sign-in and
// approval happen in the player's browser (browser.js); the server talks to Steam (sow-data steam.rs).
(function () {
  'use strict';

  const host = window.SOW_steamHost;
  const SESSION = 'sow_steam_session';
  const GUEST = 'sow_steam_guest';
  const ORDERS = 'sow_steam_orders';

  const read = (key, fallback) => {
    try {
      return JSON.parse(localStorage.getItem(key)) || fallback;
    } catch {
      return fallback;
    }
  };
  const write = (key, value) => localStorage.setItem(key, JSON.stringify(value));

  let guest = read(GUEST, '');
  if (!guest) {
    guest = 'guest-' + crypto.randomUUID();
    write(GUEST, guest);
  }
  const session = () => read(SESSION, null);

  async function api(path, body) {
    const current = session();
    const response = await fetch(String(window.SOW_DATABASE_URL).replace(/\/$/, '') + '/store/steam/' + path, {
      method: body ? 'POST' : 'GET',
      headers: {
        Accept: 'application/json',
        ...(body ? { 'Content-Type': 'application/json' } : {}),
        ...(current ? { 'X-Platform-Auth': current.signed } : {}),
      },
      body: body ? JSON.stringify(body) : undefined,
    });
    if (response.status === 401) localStorage.removeItem(SESSION);
    if (!response.ok) throw new Error('Steam ' + path + ' failed: ' + response.status);
    return response.json();
  }

  async function login() {
    const query = await host.signIn();
    if (!query) return;
    const player = await api('login', { query });
    write(SESSION, { id: player.player_id, signed: player.player_signed });
  }

  async function openOrder(productSku) {
    if (!session() && !(await window.SOW_jestLogin('gem_shop'))) return { cancelled: true };
    const result = await host.approveOrder({
      token: session().signed,
      product_id: productSku,
      language: String(window.SOW_LOCALE || ''),
    });
    if (result.status !== 401) return result;
    // The sign-in expired: ask for it again and open the order once more.
    localStorage.removeItem(SESSION);
    return null;
  }

  const forget = (orderId) => write(ORDERS, read(ORDERS, []).filter((id) => id !== orderId));

  window.JestSDK = {
    init: async () => {},
    getPlayer: () => {
      const current = session();
      return { playerId: current ? current.id : guest, registered: Boolean(current) };
    },
    getPlayerSigned: async () => ({ playerSigned: session()?.signed || null }),
    login,
    payments: {
      getProducts: () => api('products'),
      beginPurchase: async ({ productSku }) => {
        const opened = (await openOrder(productSku)) || (await openOrder(productSku));
        if (opened?.cancelled) return { result: 'cancel' };
        if (!opened?.order_id) throw new Error('Steam order was not opened: ' + opened?.status);
        // Steam charges only a player who comes back from its page.
        if (!opened.returned) return { result: 'cancel' };
        write(ORDERS, [...read(ORDERS, []), opened.order_id].slice(-10));
        const settled = await api('orders/settle', { order_ids: [opened.order_id], capture: true });
        if (!settled.purchases.length) {
          forget(opened.order_id);
          return { result: 'cancel' };
        }
        return { result: 'success', purchaseSigned: settled.purchases_signed };
      },
      // Charged orders whose gems this device has not seen arrive yet.
      getIncompletePurchases: async () => {
        const orders = read(ORDERS, []);
        if (!orders.length || !session()) return { purchases: [] };
        const settled = await api('orders/settle', { order_ids: orders });
        write(ORDERS, settled.purchases.map((purchase) => purchase.purchaseToken));
        return { purchases: settled.purchases, purchasesSigned: settled.purchases_signed };
      },
      completePurchase: async ({ purchaseToken }) => forget(purchaseToken),
    },
  };

  // Jest shares match results in its own chat; Steam has nowhere to send them.
  const style = document.createElement('style');
  style.textContent = '[data-jest-share-result]{display:none!important}';
  document.head.append(style);
})();
