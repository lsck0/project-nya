// The browser's half of std/http/auth: passkeys, and the puzzle a login may owe.
//
// <form data-passkey="login | register | enrol | prove"> or a button in a form marked so runs one ceremony and loads
// `data-landing` or the page again. What went wrong goes into the form's <output>.
// <form data-work action="/api/login"> solves the puzzle of a busy address before it is sent.
"use strict";

(() => {
  // The puzzle's workers run this file too, and have no page.
  if (typeof document === "undefined") return;
  const PATH = "/api/passkeys/";

  const bytesOf = (text) =>
    Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (character) => character.charCodeAt(0));
  const textOf = (buffer) =>
    btoa(String.fromCharCode(...new Uint8Array(buffer))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  const credentialsOf = (list) => list.map((id) => ({ type: "public-key", id: bytesOf(id) }));
  const valueOf = (form, name) => form.elements.namedItem(name)?.value || "";

  const post = async (path, body) => {
    const request = { method: "POST", credentials: "same-origin" };
    if (body !== undefined) {
      request.headers = { "Content-Type": "application/json" };
      request.body = JSON.stringify(body);
    }
    const answer = await fetch(PATH + path, request);
    if (!answer.ok) {
      const problem = await answer.json().catch(() => ({}));
      throw new Error(problem.detail || "the server refused it (" + answer.status + ")");
    }
    const text = await answer.text();
    return text === "" ? null : JSON.parse(text);
  };

  const create = async (path, form, asked) => {
    const ceremony = await post(path + "/begin", asked);
    const { response } = await navigator.credentials.create({
      publicKey: {
        challenge: bytesOf(ceremony.challenge),
        rp: { id: ceremony.party, name: ceremony.service },
        user: { id: bytesOf(ceremony.handle), name: ceremony.name, displayName: ceremony.name },
        pubKeyCredParams: ceremony.algorithms.map((alg) => ({ type: "public-key", alg })),
        excludeCredentials: credentialsOf(ceremony.known),
        authenticatorSelection: { residentKey: "required", requireResidentKey: true, userVerification: "required" },
        attestation: ceremony.wants_model ? "direct" : "none",
      },
    });
    const finished = {
      client_data: textOf(response.clientDataJSON),
      attestation: textOf(response.attestationObject),
      name: valueOf(form, "passkey_name"),
      invite: valueOf(form, "invite"),
    };
    await post(path + "/finish", finished);
  };

  // No name goes along: the authenticator offers its own passkeys of this site and says whose they are.
  const get = async (path) => {
    const ceremony = await post("login/begin");
    const { rawId, response } = await navigator.credentials.get({
      publicKey: { challenge: bytesOf(ceremony.challenge), rpId: ceremony.party, userVerification: "required" },
    });
    await post(path, {
      credential: textOf(rawId),
      handle: response.userHandle === null ? "" : textOf(response.userHandle),
      client_data: textOf(response.clientDataJSON),
      authenticator_data: textOf(response.authenticatorData),
      signature: textOf(response.signature),
    });
  };

  const CEREMONIES = {
    login: () => get("login/finish"),
    prove: () => get("prove"),
    register: (form) => create("register", form, { name: valueOf(form, "name") }),
    enrol: (form) => create("enrol", form),
  };

  // While capturing, so the page's own handler never sees such a form.
  document.addEventListener(
    "submit",
    async (event) => {
      const form = event.target;
      const run = CEREMONIES[event.submitter?.dataset.passkey || form.dataset.passkey];
      if (!run) return;
      event.preventDefault();
      event.stopPropagation();

      const output = form.querySelector("output");
      const say = (text) => {
        if (output) output.textContent = text;
      };
      if (!window.PublicKeyCredential) return say("This browser has no passkeys.");

      form.inert = true;
      try {
        await run(form);
        // Only a page of this site: the attribute is the page's own, and may still have been filled from a query.
        const landing = new URL(form.dataset.landing || location.href, location.href);
        if (landing.origin === location.origin) location.assign(landing);
        else location.reload();
      } catch (failure) {
        // A prompt that was closed and one that ran out of time look the same.
        say(failure.name === "NotAllowedError" ? "Cancelled. Try again, or use another way." : "It failed: " + failure.message);
      } finally {
        form.inert = false;
      }
    },
    true,
  );
})();

(() => {
  // SHA-256 of a short ASCII text by hand: the browser's own answers with a promise, a thousand times too slow here.
  const ROUND = new Int32Array([
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
  ]);
  const START = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
  const words = new Int32Array(64);
  const turn = (word, bits) => (word >>> bits) | (word << (32 - bits));

  const compress = (state, view, offset) => {
    for (let index = 0; index < 16; index++) words[index] = view.getInt32(offset + index * 4);
    for (let index = 16; index < 64; index++) {
      const early = words[index - 15];
      const late = words[index - 2];
      const small = turn(early, 7) ^ turn(early, 18) ^ (early >>> 3);
      const large = turn(late, 17) ^ turn(late, 19) ^ (late >>> 10);
      words[index] = words[index - 16] + small + words[index - 7] + large;
    }
    let a = state[0], b = state[1], c = state[2], d = state[3];
    let e = state[4], f = state[5], g = state[6], h = state[7];
    for (let index = 0; index < 64; index++) {
      const mixed = (turn(e, 6) ^ turn(e, 11) ^ turn(e, 25)) + ((e & f) ^ (~e & g));
      const first = (h + mixed + ROUND[index] + words[index]) | 0;
      const second = ((turn(a, 2) ^ turn(a, 13) ^ turn(a, 22)) + ((a & b) ^ (a & c) ^ (b & c))) | 0;
      h = g; g = f; f = e; e = (d + first) | 0; d = c; c = b; b = a; a = (first + second) | 0;
    }
    state[0] += a; state[1] += b; state[2] += c; state[3] += d;
    state[4] += e; state[5] += f; state[6] += g; state[7] += h;
  };

  // Gives the digest's first word for a count after the challenge, which holds every zero bit a puzzle can ask for. The
  // challenge's whole blocks are done once, and the digits of a count are written into the last block by hand.
  const solver = (challenge) => {
    const whole = challenge.length - (challenge.length % 64);
    const start = new Int32Array(START);
    const head = new DataView(new ArrayBuffer(whole));
    for (let index = 0; index < whole; index++) head.setUint8(index, challenge.charCodeAt(index));
    for (let block = 0; block < whole; block += 64) compress(start, head, block);
    const state = new Int32Array(8);
    const tail = new Uint8Array(128);
    const view = new DataView(tail.buffer);
    const rest = challenge.length - whole;
    for (let index = 0; index < rest; index++) tail[index] = challenge.charCodeAt(whole + index);
    let width = 0;
    let size = 64;
    return (count) => {
      let digits = 1;
      for (let value = count; value >= 10; value = Math.floor(value / 10)) digits++;
      if (digits !== width) {
        // The padding and the length of the message change only where a count gains a digit.
        width = digits;
        tail.fill(0, rest + digits);
        tail[rest + digits] = 0x80;
        size = rest + digits + 9 > 64 ? 128 : 64;
        view.setUint32(size - 4, (challenge.length + digits) * 8);
      }
      for (let value = count, at = rest + digits - 1; at >= rest; at--, value = Math.floor(value / 10)) {
        tail[at] = 48 + (value % 10);
      }
      state.set(start);
      for (let block = 0; block < size; block += 64) compress(state, view, block);
      return state[0];
    };
  };

  // In a worker: the counts `first`, `first + step`, ... until one has the zero bits, which goes back as the answer.
  if (typeof document === "undefined") {
    self.onmessage = (event) => {
      const { challenge, bits, first, step } = event.data;
      const firstWord = solver(challenge);
      for (let count = first; ; count += step) {
        if (Math.clz32(firstWord(count)) >= bits) {
          self.postMessage(String(count));
          return;
        }
      }
    };
    return;
  }

  // Where this script was loaded from, for the workers: a policy that lets scripts come from the site alone lets them.
  const SCRIPT = document.currentScript ? document.currentScript.src : "";
  const WORKERS_MAX = 8;

  // On every thread but the page's, so the page does not freeze while the form is inert.
  const solveInWorkers = (challenge, bits) =>
    new Promise((resolve, reject) => {
      const count = Math.max(1, Math.min(navigator.hardwareConcurrency || 2, WORKERS_MAX));
      const workers = [];
      const stop = () => workers.forEach((worker) => worker.terminate());
      try {
        for (let index = 0; index < count; index++) {
          const worker = new Worker(SCRIPT);
          workers.push(worker);
          worker.onmessage = (event) => {
            stop();
            resolve(event.data);
          };
          worker.onerror = () => {
            stop();
            reject(new Error("no worker"));
          };
          worker.postMessage({ challenge, bits, first: index, step: count });
        }
      } catch (failure) {
        stop();
        reject(failure);
      }
    });

  // Where there is no worker: on the page's own thread, which is given back every so often.
  const solveHere = async (challenge, bits) => {
    const firstWord = solver(challenge);
    for (let count = 0; ; count++) {
      if (Math.clz32(firstWord(count)) >= bits) return String(count);
      if (count % 20000 === 0) await new Promise((resume) => setTimeout(resume));
    }
  };

  const solve = (challenge, bits) =>
    SCRIPT === "" ? solveHere(challenge, bits) : solveInWorkers(challenge, bits).catch(() => solveHere(challenge, bits));

  const hide = (form, name, value) => {
    const input = document.createElement("input");
    Object.assign(input, { type: "hidden", name, value });
    form.append(input);
  };

  document.addEventListener("submit", async (event) => {
    const form = event.target;
    if (!form.matches("form[data-work]") || form.elements.namedItem("work")) return;
    event.preventDefault();
    const sender = event.submitter;

    form.inert = true;
    try {
      const name = form.elements.namedItem("name")?.value ?? "";
      const answer = await fetch("/api/login/challenge", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ name }),
      });
      if (!answer.ok) throw new Error("no puzzle (" + answer.status + ")");
      const { challenge, bits } = await answer.json();
      const work = await solve(challenge, bits);
      hide(form, "challenge", challenge);
      hide(form, "work", work);
    } catch {
      // Sent without, it is answered as it would be with scripts off.
      hide(form, "work", "");
    }
    form.inert = false;
    form.requestSubmit(sender);
  });
})();
