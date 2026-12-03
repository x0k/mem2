// The bundled UI: one file, no build step, no dependencies.
//
// It talks to the same origin the page came from, so no CORS is needed for it and
// `MEM2_CORS_ORIGINS` can stay empty. The token is kept in localStorage on purpose:
// this is a single-user box behind a login-less port, and re-typing the token on
// every reload would push people towards weaker setups. "Forget" clears it, and a
// browser profile you do not use for anything else is the actual boundary here.
(() => {
  "use strict";

  const TOKEN_KEY = "mem2.token";
  const $ = (id) => document.getElementById(id);

  const tokenInput = $("token");
  tokenInput.value = localStorage.getItem(TOKEN_KEY) || "";
  $("auth-hint").textContent = window.MEM2_TOKEN_REQUIRED
    ? "This instance requires the MEM2_TOKEN value."
    : "This instance has no token configured; the field is unused.";

  $("token").addEventListener("change", () => {
    const v = tokenInput.value.trim();
    if (v) localStorage.setItem(TOKEN_KEY, v);
    else localStorage.removeItem(TOKEN_KEY);
  });

  $("forget").addEventListener("click", () => {
    tokenInput.value = "";
    localStorage.removeItem(TOKEN_KEY);
  });

  function authHeaders(extra) {
    const headers = Object.assign({}, extra);
    const token = (localStorage.getItem(TOKEN_KEY) || "").trim();
    if (token) headers["Authorization"] = "Bearer " + token;
    return headers;
  }

  // One place that turns a failed API call into a readable line, because the API
  // answers every error as {error, message} and a bare status code tells you nothing.
  async function call(path, options) {
    const response = await fetch(path, options);
    const text = await response.text();
    let body = null;
    try {
      body = text ? JSON.parse(text) : null;
    } catch (_) {
      body = null;
    }
    if (!response.ok) {
      const message = body && body.message ? body.message : text || response.statusText;
      throw new Error(`${response.status}: ${message}`);
    }
    return body;
  }

  // Escapes for both text and attribute positions: the old textContent/innerHTML
  // trick leaves quotes untouched, which is not safe inside href="…" for a URL that
  // came back from a web search.
  function esc(value) {
    const text = value === null || value === undefined ? "" : String(value);
    return text
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function renderNotes(notes) {
    const box = $("notes");
    box.innerHTML = "";
    for (const note of notes || []) {
      const p = document.createElement("p");
      p.className = "note";
      p.textContent = note;
      box.appendChild(p);
    }
  }

  function renderResults(data) {
    const list = $("results");
    list.innerHTML = "";

    $("meta").textContent = `${data.total} match${data.total === 1 ? "" : "es"} · ${data.mode} · ${data.took_ms} ms`;

    for (const hit of data.results) {
      const card = document.createElement("article");
      const title = hit.title || hit.document_id;
      const link = hit.url
        ? `<a href="${esc(hit.url)}" rel="noreferrer noopener">${esc(title)}</a>`
        : esc(title);

      const tags = [
        `<span class="tag">${esc(hit.matched)}</span>`,
        `<span class="tag">${esc(hit.source_type)}</span>`,
        ...(hit.tags || []).map(
          (tag) =>
            `<span class="tag" title="${esc(tag.kind)}">${esc(tag.label)}</span>`,
        ),
        hit.domain ? `<span class="tag">${esc(hit.domain)}</span>` : "",
        `<span class="tag">${esc(hit.captured_at)}</span>`,
        hit.chunk_ordinal !== null && hit.chunk_ordinal !== undefined
          ? `<span class="tag">chunk ${esc(hit.chunk_ordinal)}</span>`
          : "",
        hit.distance !== null && hit.distance !== undefined
          ? `<span class="tag">d=${Number(hit.distance).toFixed(3)}</span>`
          : "",
      ].join("");

      card.innerHTML =
        `<h2>${link}</h2><div class="tags">${tags}</div>` +
        `<p class="snippet">${esc(hit.snippet)}</p>`;
      list.appendChild(card);
    }
  }

  function renderError(target, error) {
    const p = document.createElement("p");
    p.className = "meta err";
    p.textContent = String(error.message || error);
    $(target).innerHTML = "";
    $(target).appendChild(p);
  }

  async function search() {
    const params = new URLSearchParams();
    params.set("q", $("q").value);
    params.set("mode", $("mode").value);
    for (const key of ["source_type", "domain", "since", "until", "tag"]) {
      const value = $(key).value.trim();
      if (value) params.set(key, value);
    }
    try {
      const data = await call("/search?" + params.toString(), { headers: authHeaders() });
      renderNotes(data.notes);
      renderResults(data);
      loadTags();
    } catch (error) {
      renderError("results", error);
      $("meta").textContent = "";
    }
  }

  $("go").addEventListener("click", search);
  $("q").addEventListener("keydown", (event) => {
    if (event.key === "Enter") search();
  });

  $("save").addEventListener("click", () => {
    const body = $("body").value;
    if (!body.trim()) {
      renderError("capture-meta", { message: "nothing to capture: the text is empty" });
      return;
    }
    const payload = { body };
    if ($("title").value.trim()) payload.title = $("title").value.trim();
    if ($("url").value.trim()) payload.url = $("url").value.trim();
    payload.source_type = $("capture_source_type").value;

    call("/capture", {
      method: "POST",
      headers: authHeaders({ "Content-Type": "application/json" }),
      body: JSON.stringify(payload),
    })
      .then((out) => {
        $("capture-meta").textContent = `${out.status}: ${out.id} · ${out.chunk_count} chunks`;
        $("body").value = "";
      })
      .catch((error) => renderError("capture-meta", error));
  });

  // ---- tags -----------------------------------------------------------------
  // The list is small (a few topics plus two other questions), so refreshing it
  // after each search is cheaper than reasoning about when it could have changed.
  async function loadTags() {
    try {
      const data = await call("/tags", { headers: authHeaders() });
      const select = $("tag");
      const current = select.value;
      select.innerHTML = '<option value="">any</option>';
      for (const tag of data.tags || []) {
        const option = document.createElement("option");
        option.value = tag.label;
        option.textContent = `${tag.kind}: ${tag.label} (${tag.count})`;
        select.appendChild(option);
      }
      if ([...select.options].some((option) => option.value === current)) {
        select.value = current;
      }
    } catch (_) {
      // A missing token or an old database is not worth interrupting search over;
      // the tag menu simply stays empty.
    }
  }

  // ---- discover -------------------------------------------------------------
  // Results are shown, never stored. "Capture" is the explicit action that sends a
  // result through the same /capture shape as a pasted note.
  async function discover() {
    const query = $("discover-q").value.trim();
    if (!query) {
      $("discover-meta").textContent = "type something to discover";
      return;
    }
    $("discover-meta").textContent = "searching…";
    $("discover-results").innerHTML = "";
    try {
      const data = await call("/discover", {
        method: "POST",
        headers: authHeaders({ "Content-Type": "application/json" }),
        body: JSON.stringify({ query, max_results: 5 }),
      });
      renderDiscover(data);
    } catch (error) {
      $("discover-meta").textContent = String(error.message || error);
      $("discover-meta").className = "meta err";
    }
  }

  function renderDiscover(data) {
    const list = $("discover-results");
    list.innerHTML = "";
    $("discover-meta").textContent = `${data.results.length} result${
      data.results.length === 1 ? "" : "s"
    } · ${data.took_ms} ms · not saved`;
    $("discover-meta").className = "meta";

    for (const result of data.results) {
      const card = document.createElement("article");
      const title = result.title || result.url || "untitled result";
      const link = result.url
        ? `<a href="${esc(result.url)}" rel="noreferrer noopener">${esc(title)}</a>`
        : esc(title);
      const score =
        result.score !== null && result.score !== undefined
          ? `<span class="tag">score ${Number(result.score).toFixed(3)}</span>`
          : "";
      card.innerHTML =
        `<h2>${link}</h2><div class="tags">${score}</div>` +
        `<p class="snippet">${esc((result.content || "").slice(0, 600))}</p>`;

      const row = document.createElement("div");
      row.className = "row";
      const button = document.createElement("button");
      button.textContent = "Capture";
      const status = document.createElement("span");
      status.className = "meta";
      button.addEventListener("click", () => captureDiscovered(result, button, status));
      row.appendChild(button);
      row.appendChild(status);
      card.appendChild(row);
      list.appendChild(card);
    }
  }

  async function captureDiscovered(result, button, status) {
    const body = (result.content || "").trim();
    if (!body) {
      status.textContent = "this result has no excerpt to capture";
      status.className = "meta err";
      return;
    }
    const payload = { body, source_type: "web" };
    if (result.title) payload.title = result.title;
    if (result.url) payload.url = result.url;
    button.disabled = true;
    status.textContent = "capturing…";
    status.className = "meta";
    try {
      const out = await call("/capture", {
        method: "POST",
        headers: authHeaders({ "Content-Type": "application/json" }),
        body: JSON.stringify(payload),
      });
      status.textContent = `${out.status}: ${out.id}`;
      status.className = "meta ok";
      loadTags();
    } catch (error) {
      status.textContent = String(error.message || error);
      status.className = "meta err";
    } finally {
      button.disabled = false;
    }
  }

  $("discover").addEventListener("click", discover);
  $("discover-q").addEventListener("keydown", (event) => {
    if (event.key === "Enter") discover();
  });

  loadTags();
})();
