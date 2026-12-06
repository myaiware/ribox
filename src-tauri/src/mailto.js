// WebKit dropped registerProtocolHandler, so webmails had no way to offer to open email links.
// Ribox reads the page's mailto handler with __riboxMailHandler() and asks the user before using it.
(() => {
  if (window.top !== window || !window.isSecureContext || window.__riboxMailHandler) return;

  const SAFELISTED = new Set([
    'bitcoin', 'ftp', 'ftps', 'geo', 'im', 'irc', 'ircs', 'magnet', 'mailto', 'matrix', 'mms', 'news',
    'nntp', 'openpgp4fpr', 'sftp', 'sip', 'sms', 'smsto', 'ssh', 'tel', 'urn', 'webcal', 'wtai', 'xmpp',
  ]);
  let registered = null;

  // The checks of the HTML spec's "normalize protocol handler parameters".
  const normalize = (count, rawScheme, rawUrl) => {
    if (count < 2) throw new TypeError(`2 arguments required, but only ${count} present.`);
    const scheme = `${rawScheme}`.replace(/[A-Z]/g, (c) => c.toLowerCase());
    const url = `${rawUrl}`;
    if (!SAFELISTED.has(scheme) && !/^web\+[a-z]+$/.test(scheme)) {
      throw new DOMException(`The scheme '${scheme}' doesn't belong to the scheme allowlist.`, 'SecurityError');
    }
    if (!url.includes('%s')) throw new DOMException("The url provided doesn't contain '%s'.", 'SyntaxError');
    let parsed;
    try {
      parsed = new URL(url, document.baseURI);
    } catch {
      throw new DOMException(`The url '${url}' is invalid.`, 'SyntaxError');
    }
    if (!/^https?:$/.test(parsed.protocol) || parsed.origin !== window.location.origin) {
      throw new DOMException("Can only register a handler in the document's origin.", 'SecurityError');
    }
    return { scheme, url: parsed.href };
  };

  const methods = {
    registerProtocolHandler(scheme, url) {
      const handler = normalize(arguments.length, scheme, url);
      // Ribox takes none longer, and the poll reads this one every few seconds.
      if (handler.scheme === 'mailto' && handler.url.length <= 2048) registered = handler.url;
    },
    unregisterProtocolHandler(scheme, url) {
      normalize(arguments.length, scheme, url);
    },
  };
  for (const [name, value] of Object.entries(methods)) {
    Object.defineProperty(Navigator.prototype, name, { value, writable: true, enumerable: true, configurable: true });
  }
  Object.defineProperty(window, '__riboxMailHandler', { value: () => registered });
})();
