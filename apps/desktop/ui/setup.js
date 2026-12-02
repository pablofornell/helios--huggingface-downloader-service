"use strict";

// The setup page runs on the local app origin. The only thing it can ask the
// shell for is `connect_server` (see capabilities/default.json).
(function () {
  var form = document.getElementById("form");
  var input = document.getElementById("server");
  var submit = document.getElementById("submit");
  var status = document.getElementById("status");
  var statusText = document.getElementById("status-text");
  var params = new URLSearchParams(window.location.search);

  function show(kind, text) {
    status.hidden = false;
    status.classList.toggle("error", kind === "error");
    statusText.textContent = text;
    input.setAttribute("aria-invalid", kind === "error" ? "true" : "false");
  }

  function hide() {
    status.hidden = true;
    input.removeAttribute("aria-invalid");
  }

  function invoke(cmd, args) {
    var internals = window.__TAURI_INTERNALS__;
    if (!internals || typeof internals.invoke !== "function") {
      return Promise.reject("This page must be opened inside the HGDS desktop app.");
    }
    return internals.invoke(cmd, args);
  }

  var server = params.get("server") || params.get("connecting") || "";
  input.value = server;

  if (params.get("connecting")) {
    // The shell is already contacting the saved server and will navigate on its own.
    submit.disabled = true;
    show("info", "Connecting to " + params.get("connecting") + "...");
  } else if (params.get("error") === "redirect") {
    show(
      "error",
      "The server sent the app to a different address: " + (params.get("to") || "unknown") + ". Enter that address if you trust it."
    );
  } else if (params.get("error") === "timeout") {
    show(
      "error",
      (server || "The server") + " did not answer in time. Check that it is the HGDS server, that it is running and that you are on the same network, or enter a different address."
    );
  } else if (params.get("error") === "certificate") {
    show(
      "error",
      (server || "The server") + " uses a certificate that this computer does not trust, for example a self-signed one. Use an address with a trusted certificate."
    );
  } else if (params.get("error") === "not-hgds") {
    show(
      "error",
      (server || "The server") + " answered, but it is not an HGDS server. Check the address and the port."
    );
  } else if (params.get("error") === "unreachable") {
    show(
      "error",
      "Could not reach " + (server || "the server") + ". Check that it is running and that you are on the same network, or enter a different address."
    );
  }

  input.addEventListener("input", function () {
    if (!submit.disabled) hide();
  });

  form.addEventListener("submit", function (event) {
    event.preventDefault();
    if (submit.disabled) return;
    submit.disabled = true;
    show("info", "Connecting...");
    invoke("connect_server", { url: input.value })
      .then(function () {
        // The window is navigating to the server; keep the message until it does.
        show("info", "Connected. Opening HGDS...");
      })
      .catch(function (err) {
        submit.disabled = false;
        show("error", typeof err === "string" ? err : "Something went wrong. Please try again.");
        input.focus();
      });
  });

  input.focus();
  input.select();
})();
