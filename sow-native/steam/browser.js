// Steam pages open in the player's own browser, never in a game window: the player types the Steam
// password only there. Steam sends the browser back to a one-use address on this computer.
const { app, ipcMain, shell } = require('electron');
const { randomUUID } = require('crypto');
const http = require('http');
const https = require('https');

// A development run may point at a stand-in for the game API and Steam.
const API = (!app.isPackaged && process.env.SOW_STEAM_GAME_API) || 'https://shacklesofwar.com/api';
const OPENID = (!app.isPackaged && process.env.SOW_STEAM_OPENID) || 'https://steamcommunity.com/openid/login';

const MAX_WAIT_MS = 10 * 60 * 1000;
// Back in the game without an answer: the browser page was closed or is still being used.
const FOCUSED_WAIT_MS = 60 * 1000;
const DONE_PAGE = `<!doctype html><meta charset="utf-8"><title>Shackles of War</title>
<body style="margin:0;height:100vh;display:grid;place-content:center;text-align:center;background:#0a0a0f;color:#f3d27a;font:700 28px serif">
<div style="font-size:72px">✓</div>Shackles of War</body>`;

/** Opens the page and resolves with the query Steam returned, or null if the player never came back. */
function visit(win, pageFor) {
  return new Promise((resolve, reject) => {
    const path = '/' + randomUUID();
    let focusTimer;
    const server = http.createServer((request, response) => {
      const { pathname, search } = new URL(request.url, 'http://127.0.0.1');
      if (pathname !== path) {
        response.writeHead(404).end();
        return;
      }
      response.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8', Connection: 'close' });
      response.end(DONE_PAGE);
      finish(search.slice(1));
      if (!win.isDestroyed()) {
        if (win.isMinimized()) win.restore();
        win.focus();
      }
    });
    const onFocus = () => {
      clearTimeout(focusTimer);
      focusTimer = setTimeout(() => finish(null), FOCUSED_WAIT_MS);
    };
    const onBlur = () => clearTimeout(focusTimer);
    const maxTimer = setTimeout(() => finish(null), MAX_WAIT_MS);
    function finish(answer) {
      clearTimeout(maxTimer);
      clearTimeout(focusTimer);
      win.off('focus', onFocus);
      win.off('blur', onBlur);
      server.close();
      resolve(answer);
    }
    win.on('focus', onFocus);
    win.on('blur', onBlur);
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const origin = `http://127.0.0.1:${server.address().port}`;
      shell.openExternal(pageFor(origin, origin + path)).catch(() => finish(null));
    });
  });
}

function signIn(win) {
  return visit(win, (origin, back) => {
    const page = new URL(OPENID);
    const select = 'http://specs.openid.net/auth/2.0/identifier_select';
    for (const [name, value] of Object.entries({
      ns: 'http://specs.openid.net/auth/2.0',
      mode: 'checkid_setup',
      return_to: back,
      realm: origin,
      identity: select,
      claimed_id: select,
    })) {
      page.searchParams.set(`openid.${name}`, value);
    }
    return page.href;
  });
}

/** Steam documents only IPv4 for the buyer's address, so the order is opened over IPv4. */
function postOrder({ token, product_id, language }) {
  const body = JSON.stringify({ product_id, language });
  const target = new URL(API + '/store/steam/orders');
  return new Promise((resolve, reject) => {
    const request = (target.protocol === 'http:' ? http : https).request(
      target,
      {
        method: 'POST',
        family: 4,
        timeout: 30_000,
        headers: {
          'Content-Type': 'application/json',
          'Content-Length': Buffer.byteLength(body),
          'X-Platform-Auth': token,
        },
      },
      (response) => {
        let text = '';
        response.setEncoding('utf8');
        response.on('data', (chunk) => (text += chunk));
        response.on('error', reject);
        response.on('end', () => {
          try {
            resolve({ status: response.statusCode, ...(response.statusCode === 200 ? JSON.parse(text) : {}) });
          } catch (error) {
            reject(error);
          }
        });
      },
    );
    request.on('timeout', () => request.destroy(new Error('order request timed out')));
    request.on('error', reject);
    request.end(body);
  });
}

async function approveOrder(win, order) {
  const opened = await postOrder(order);
  if (opened.status !== 200) return { status: opened.status };
  const page = new URL(opened.steam_url);
  const steamPage = page.protocol === 'https:' && /(^|\.)(steampowered|steamcommunity)\.com$/.test(page.hostname);
  if (!steamPage && app.isPackaged) throw new Error('order approval page is not on Steam');
  const answer = await visit(win, (_origin, back) => {
    page.searchParams.set('returnurl', back);
    return page.href;
  });
  return { status: 200, order_id: opened.order_id, returned: answer !== null };
}

module.exports = function steamBrowser(win) {
  let busy = false;
  const handle = (channel, run) =>
    ipcMain.handle(channel, async (event, payload) => {
      if (!event.senderFrame?.url.startsWith('sow://app/')) throw new Error('not the game');
      if (busy) throw new Error('a Steam page is already open');
      busy = true;
      try {
        return await run(payload);
      } finally {
        busy = false;
      }
    });
  handle('steam:sign-in', () => signIn(win));
  handle('steam:approve-order', (order) => approveOrder(win, order));
};
