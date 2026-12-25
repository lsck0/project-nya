// The browser's end of a resumable stream of std/http/sockets, whose first lines say what each letter means.
//
//   const stream = nyaStreamOpen("/ws/notes", {
//     onMessage: (text) => render(JSON.parse(text)),
//     onState: (state) => (badge.textContent = state), // "connecting", "live", "reconnecting", "closed"
//     onResync: (unsent) => refresh(),                 // the window was gone: fetch the state again
//   });
//   stream.send("now"); // false: too long, or too much waits already
//
// More handlers: onDropped(text) for a message the server closed over as too big, which is not sent again, and
// messageBytesMax for a server whose websocket.Limits.message_bytes_max is not its default.
(function () {
  "use strict";
  const BACKOFF_BASE_MS = 500;
  const BACKOFF_CAP_MS = 15000;
  // Well inside the 64 messages the server keeps.
  const ACK_EVERY = 16;
  const ACK_DELAY_MS = 1000;
  // Past it send refuses: a page offline that long has something to tell its user.
  const OUTBOX_MESSAGES = 256;
  // websocket.Limits.message_bytes_max, less ENVELOPE_BYTES_MAX of std/http/sockets.
  const MESSAGE_BYTES = 65536;
  const ENVELOPE_BYTES = 23;
  // A connection that ends sooner counts as another failed try, or one that breaks at once would be retried without rest.
  const STEADY_MS = 10000;
  const TOO_BIG = 1009;
  // The bytes of `words` in UTF-8, counted as `TextEncoder` would write them, without writing them: a lone surrogate is
  // the three bytes of U+FFFD.
  function utf8Length(words) {
    let bytes = 0;
    for (let index = 0; index < words.length; index++) {
      const unit = words.charCodeAt(index);
      if (unit < 0x80) bytes += 1;
      else if (unit < 0x800) bytes += 2;
      else if (unit >= 0xD800 && unit < 0xDC00 && index + 1 < words.length) {
        const next = words.charCodeAt(index + 1);
        if (next >= 0xDC00 && next < 0xE000) { bytes += 4; index++; } else bytes += 3;
      } else bytes += 3;
    }
    return bytes;
  }

  function nyaStreamOpen(path, handlers) {
    const url = (location.protocol === "https:" ? "wss://" : "ws://") + location.host + path;
    let socket = null, token = null, live = false, closed = false;
    let seen = 0, acked = 0, sentLast = 0, outbox = [];
    const bytesMax = (handlers.messageBytesMax || MESSAGE_BYTES) - ENVELOPE_BYTES;
    let attempt = 0, liveSince = 0, retryTimer = 0, ackTimer = 0, state = "";

    function stateSet(name) {
      if (name === state) return;
      state = name;
      if (handlers.onState) handlers.onState(name);
    }

    function ackSend() {
      clearTimeout(ackTimer);
      ackTimer = 0;
      if (!live || seen <= acked) return;
      socket.send("a " + seen);
      acked = seen;
    }

    function outboxFlush() {
      for (const message of outbox) socket.send("m " + message.number + " " + message.text);
    }

    function wentLive() {
      live = true;
      liveSince = Date.now();
      outboxFlush();
      stateSet("live");
    }

    // The server took none of the messages from the one it closed over on, so those behind it move up one number.
    function largestDrop() {
      if (outbox.length === 0) return;
      let largest = outbox[0];
      for (const message of outbox) if (message.bytes > largest.bytes) largest = message;
      outbox = outbox.filter((message) => message !== largest);
      for (const message of outbox) if (message.number > largest.number) message.number--;
      sentLast--;
      if (handlers.onDropped) handlers.onDropped(largest.text);
    }

    function receive(text) {
      const kind = text.charAt(0);
      if (kind === "m") {
        const at = text.indexOf(" ", 2);
        const number = Number(text.slice(2, at));
        if (number <= seen) return;
        seen = number;
        if (handlers.onMessage) handlers.onMessage(text.slice(at + 1));
        if (seen - acked >= ACK_EVERY) ackSend();
        else if (!ackTimer) ackTimer = setTimeout(ackSend, ACK_DELAY_MS);
        return;
      }
      if (kind === "a") {
        const upTo = Number(text.slice(2));
        outbox = outbox.filter((message) => message.number > upTo);
        return;
      }
      const parts = text.split(" ");
      if (kind === "n") {
        // A connection lost before this arrived leaves the numbers as they were, so what waits is sent as it stands.
        token = parts[1]; seen = 0; acked = 0;
        wentLive();
      } else if (kind === "s") {
        const unsent = outbox.map((message) => message.text);
        outbox = []; sentLast = 0;
        token = parts[1]; seen = 0; acked = 0;
        wentLive();
        if (handlers.onResync) handlers.onResync(unsent);
      } else if (kind === "r") {
        const received = Number(parts[2]);
        outbox = outbox.filter((message) => message.number > received);
        wentLive();
      }
    }

    function connect() {
      retryTimer = 0;
      stateSet(token === null ? "connecting" : "reconnecting");
      const opened = new WebSocket(url);
      socket = opened;
      opened.onopen = () => opened.send(token === null ? "h" : "r " + token + " " + seen);
      opened.onmessage = (event) => { if (socket === opened) receive(String(event.data)); };
      opened.onerror = () => opened.close();
      opened.onclose = (event) => {
        if (socket !== opened) return;
        if (live && Date.now() - liveSince >= STEADY_MS) attempt = 0;
        const wasLive = live;
        socket = null; live = false;
        if (closed) return;
        if (wasLive && event.code === TOO_BIG) largestDrop();
        if (closed) return;
        stateSet("reconnecting");
        // Full jitter, so a server that restarts is not met by every page at once.
        const ceiling = Math.min(BACKOFF_CAP_MS, BACKOFF_BASE_MS * Math.pow(2, attempt));
        attempt++;
        retryTimer = setTimeout(connect, Math.random() * ceiling);
      };
    }

    connect();

    return {
      send(text) {
        if (closed || outbox.length >= OUTBOX_MESSAGES) return false;
        const words = String(text);
        // Every code unit is a byte at least: past the bound by that count it is too long, and nothing is counted.
        if (words.length > bytesMax) return false;
        const bytes = utf8Length(words);
        if (bytes > bytesMax) return false;
        const message = { number: ++sentLast, text: words, bytes };
        outbox.push(message);
        if (live) socket.send("m " + message.number + " " + message.text);
        return true;
      },
      close() {
        closed = true;
        clearTimeout(retryTimer);
        clearTimeout(ackTimer);
        if (socket !== null) socket.close(1000);
        socket = null; live = false;
        stateSet("closed");
      },
    };
  }

  window.nyaStreamOpen = nyaStreamOpen;
})();
