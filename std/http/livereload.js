// Reloads the page when the server comes back with other files, std/http/livereload.
(function () {
  "use strict";
  const BACKOFF_BASE_MS = 500;
  const BACKOFF_CAP_MS = 10000;
  let known = null, attempt = 0;

  function connect() {
    const socket = new WebSocket((location.protocol === "https:" ? "wss://" : "ws://") + location.host + "/livereload");
    socket.onmessage = (event) => {
      attempt = 0;
      if (known !== null && known !== event.data) location.reload();
      known = event.data;
    };
    socket.onerror = () => socket.close();
    socket.onclose = () => {
      setTimeout(connect, Math.random() * Math.min(BACKOFF_CAP_MS, BACKOFF_BASE_MS * Math.pow(2, attempt++)));
    };
  }

  connect();
})();
