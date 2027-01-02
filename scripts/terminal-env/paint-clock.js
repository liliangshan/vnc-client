// Only injected by the macOS e2e binary. WebKit suspends animation frames for
// occluded windows. Keep the renderer ticking without changing focus, visibility,
// clipboard, SSH traffic, xterm state or any asserted screen content.
(() => {
  const request = window.requestAnimationFrame.bind(window);
  const cancel = window.cancelAnimationFrame.bind(window);
  const pending = new Map();
  window.requestAnimationFrame = (callback) => {
    const run = (now) => {
      if (!pending.has(id)) return;
      clearTimeout(pending.get(id));
      pending.delete(id);
      callback(now);
    };
    const id = request(run);
    const fallback = () => {
      if (!document.hidden) {
        pending.set(id, setTimeout(fallback, 100));
        return;
      }
      cancel(id);
      run(performance.now());
    };
    pending.set(id, setTimeout(fallback, 50));
    return id;
  };
  window.cancelAnimationFrame = (id) => {
    clearTimeout(pending.get(id));
    pending.delete(id);
    cancel(id);
  };
})();
