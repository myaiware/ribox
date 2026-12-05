// Unread counts a page reports outside its title. Ribox reads them with __riboxBadge().
(() => {
  if (window.top !== window || window.__riboxBadge) return;
  let badge = null;
  Object.defineProperty(window, '__riboxBadge', { value: () => badge });

  const count = (value) => {
    const n = Math.floor(Number(value));
    return Number.isFinite(n) && n > 0 ? n : 0;
  };

  // A webview shows a page's own badge nowhere (WebKit lacks the API, WebView2 ignores it), so Ribox keeps it.
  if (window.Navigator) {
    Object.defineProperty(Navigator.prototype, 'setAppBadge', {
      configurable: true,
      writable: true,
      value(contents) {
        if (contents === undefined) {
          badge = 'dot';
          return Promise.resolve();
        }
        const n = Number(contents);
        if (!(n >= 0 && n <= Number.MAX_SAFE_INTEGER)) {
          return Promise.reject(new TypeError("Failed to execute 'setAppBadge' on 'Navigator': Value is outside the 'unsigned long long' value range."));
        }
        badge = Math.floor(n);
        return Promise.resolve();
      },
    });
    Object.defineProperty(Navigator.prototype, 'clearAppBadge', {
      configurable: true,
      writable: true,
      value() {
        badge = 0;
        return Promise.resolve();
      },
    });
  }

  const host = location.hostname;

  // Tauri sets window.isTauri in every webview, so Telegram Web A sends its count to window.tauri instead of the title.
  if (host === 'web.telegram.org') {
    const tauri = {};
    Object.defineProperty(tauri, 'setNotificationsCount', {
      configurable: true,
      enumerable: true,
      get: () => (amount) => {
        badge = count(amount);
        return Promise.resolve();
      },
      // Telegram installs its own bridge with Object.assign, which throws on a property without a setter.
      set() {},
    });
    Object.defineProperty(window, 'tauri', { value: tauri, configurable: true, writable: true });
  }

  // Zalo shows its count only in the favicon, drawn with fillText and exported as image/ico.
  if (host === 'chat.zalo.me') {
    const drawn = new WeakMap();
    const fillText = CanvasRenderingContext2D.prototype.fillText;
    CanvasRenderingContext2D.prototype.fillText = function (text, ...rest) {
      if (this.canvas) drawn.set(this.canvas, String(text));
      return fillText.call(this, text, ...rest);
    };
    const toDataURL = HTMLCanvasElement.prototype.toDataURL;
    HTMLCanvasElement.prototype.toDataURL = function (type, ...rest) {
      if (type === 'image/ico') {
        const text = (drawn.get(this) || '').trim();
        const n = parseInt(text, 10);
        badge = !text ? 0 : Number.isFinite(n) ? Math.max(0, n) : 'dot';
      }
      return toDataURL.call(this, type, ...rest);
    };
  }
})();
