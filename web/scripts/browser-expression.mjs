/** Give smoke-only API probes explicit auth without altering the application's fetch. */
export function browserExpression(expression) {
  return `((fetch) => (${expression}))((input, init = {}) => {
    const url = new URL(String(input), location.href);
    const headers = new Headers(init.headers);
    if (url.origin === location.origin && url.pathname.startsWith('/api/')) {
      const session = localStorage.getItem('rushdino.browser-session');
      if (session) headers.set('x-rushdino-session', session);
    }
    return window.fetch(input, {...init, headers, credentials: 'omit', redirect: 'error'});
  })`;
}
