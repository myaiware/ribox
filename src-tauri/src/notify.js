// Frames forward to the top frame, whose queue Ribox drains with __riboxTakeNotifications().
(() => {
  if (window.__riboxNotificationShim) return;
  Object.defineProperty(window, '__riboxNotificationShim', { value: true });

  const isTop = window.top === window;
  const instances = new Map();
  let nextLocal = 1;
  let send;

  const fire = (target, type) => {
    const event = new Event(type);
    target.dispatchEvent(event);
    const handler = target['on' + type];
    if (typeof handler === 'function') {
      try { handler.call(target, event); } catch (error) { console.error(error); }
    }
  };
  const click = (local) => {
    const notification = instances.get(local);
    if (notification) fire(notification, 'click');
  };
  const ours = (event, key) => {
    const data = event.data;
    if (!data || typeof data !== 'object' || !(key in data)) return null;
    event.stopImmediatePropagation();
    return data;
  };

  if (isTop) {
    const queue = [];
    const routes = new Map();
    // Random start so ids from an earlier page load never match this one.
    let nextId = Math.floor(Math.random() * 1e12) * 1000 + 1;
    const text = (value, max) => String(value ?? '').slice(0, max);
    const enqueue = (item, source, local) => {
      if (!item || typeof item !== 'object' || queue.length >= 20) return;
      const id = nextId++;
      routes.set(id, { source, local });
      if (routes.size > 100) routes.delete(routes.keys().next().value);
      queue.push({ id, title: text(item.title, 200), body: text(item.body, 500), silent: item.silent === true });
    };
    send = (item, local) => enqueue(item, null, local);
    window.addEventListener('message', (event) => {
      const data = ours(event, '__riboxNotification');
      if (data && event.source && event.source !== window) {
        enqueue(data.__riboxNotification, event.source, Number(data.local));
      }
    }, true);
    Object.defineProperty(window, '__riboxTakeNotifications', { value: () => queue.splice(0) });
    Object.defineProperty(window, '__riboxClickNotification', {
      value: (id) => {
        const route = routes.get(id);
        if (!route) return;
        if (!route.source) return click(route.local);
        try { route.source.postMessage({ __riboxClick: route.local }, '*'); } catch {}
      },
    });
  } else {
    send = (item, local) => {
      try { window.top.postMessage({ __riboxNotification: item, local }, '*'); } catch {}
    };
    window.addEventListener('message', (event) => {
      const data = ours(event, '__riboxClick');
      if (data && event.source === window.top) click(Number(data.__riboxClick));
    }, true);
  }

  class Notification extends EventTarget {
    #local;

    constructor(title, options) {
      super();
      if (arguments.length === 0) {
        throw new TypeError("Failed to construct 'Notification': 1 argument required, but only 0 present.");
      }
      const o = options ?? {};
      this.title = String(title);
      this.body = String(o.body ?? '');
      this.tag = String(o.tag ?? '');
      this.icon = String(o.icon ?? '');
      this.data = o.data ?? null;
      this.silent = o.silent === true;
      this.onclick = this.onshow = this.onclose = this.onerror = null;
      this.#local = nextLocal++;
      instances.set(this.#local, this);
      if (instances.size > 100) instances.delete(instances.keys().next().value);
      send({ title: this.title, body: this.body, silent: this.silent }, this.#local);
      setTimeout(() => fire(this, 'show'), 0);
    }

    close() {
      if (instances.delete(this.#local)) setTimeout(() => fire(this, 'close'), 0);
    }

    static get permission() { return 'granted'; }
    static get maxActions() { return 0; }
    static requestPermission(callback) {
      if (typeof callback === 'function') setTimeout(() => callback('granted'), 0);
      return Promise.resolve('granted');
    }
  }
  Object.defineProperty(window, 'Notification', { value: Notification, writable: true, configurable: true });

  const registration = window.ServiceWorkerRegistration && ServiceWorkerRegistration.prototype;
  if (registration) {
    Object.defineProperty(registration, 'showNotification', {
      configurable: true,
      writable: true,
      value(title, options) {
        try { new Notification(title, options); } catch (error) { return Promise.reject(error); }
        return Promise.resolve();
      },
    });
    Object.defineProperty(registration, 'getNotifications', {
      configurable: true,
      writable: true,
      value() { return Promise.resolve([]); },
    });
  }

  // A page in a call keeps its sound during Focus. The page gets the browser's own promise back untouched.
  const tracks = new Set();
  const capturing = () => {
    for (const track of tracks) if (track.readyState !== 'live') tracks.delete(track);
    return tracks.size > 0;
  };
  let heartbeat = 0;
  const beat = () => {
    if (!capturing()) {
      clearInterval(heartbeat);
      heartbeat = 0;
      return;
    }
    try { window.top.postMessage({ __riboxCall: true }, '*'); } catch {}
  };
  const devices = window.MediaDevices && window.MediaDevices.prototype;
  for (const name of devices ? ['getUserMedia', 'getDisplayMedia'] : []) {
    const descriptor = Object.getOwnPropertyDescriptor(devices, name);
    const original = descriptor && descriptor.value;
    if (typeof original !== 'function') continue;
    const wrapped = {
      [name](...args) {
        const result = original.apply(this, args);
        Promise.resolve(result).then((stream) => {
          try { stream.getTracks().forEach((track) => tracks.add(track)); } catch {}
          if (!isTop && !heartbeat && capturing()) {
            beat();
            heartbeat = setInterval(beat, 2000);
          }
        }, () => {});
        return result;
      },
    }[name];
    Object.defineProperty(devices, name, { ...descriptor, value: wrapped });
  }
  if (isTop) {
    // Frames in a call report every 2 s; timers in a hidden page can run late.
    let framesUntil = 0;
    window.addEventListener('message', (event) => {
      if (ours(event, '__riboxCall') && event.source !== window) framesUntil = Date.now() + 10000;
    }, true);
    Object.defineProperty(window, '__riboxInCall', { value: () => capturing() || Date.now() < framesUntil });
  }

  const permissions = navigator.permissions;
  if (permissions && typeof permissions.query === 'function') {
    const query = permissions.query.bind(permissions);
    Object.defineProperty(permissions, 'query', {
      configurable: true,
      writable: true,
      value(descriptor) {
        if (descriptor && descriptor.name === 'notifications') {
          return Promise.resolve(Object.assign(new EventTarget(), { name: 'notifications', state: 'granted', onchange: null }));
        }
        return query(descriptor);
      },
    });
  }
})();
