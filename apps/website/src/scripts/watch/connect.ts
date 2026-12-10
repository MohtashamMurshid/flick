// Pairing this browser with a Flick: the computer's Tailscale name and the
// six-digit code Flick shows, the same code another Flick pairs with.

import { DEFAULT_PORT, Server, ServerError, parseAddress, parseCode, type Saved } from "./server";
import { h } from "./ui";

export function renderConnect(root: HTMLElement, address: string | null, onConnected: (saved: Saved) => void): void {
  const addressInput = h("input", {
    id: "w-address",
    class: "w-input",
    type: "text",
    inputmode: "url",
    autocomplete: "off",
    autocapitalize: "off",
    spellcheck: "false",
    placeholder: "mac-mini.tail1234.ts.net",
    value: address ?? "",
    required: true,
    "aria-describedby": "w-address-help",
  });
  const codeInput = h("input", {
    id: "w-code",
    class: "w-input w-code",
    type: "text",
    inputmode: "numeric",
    autocomplete: "one-time-code",
    pattern: "[0-9 ]*",
    maxlength: 7,
    placeholder: "123456",
    required: true,
  });
  const problem = h("p", { class: "w-problem", role: "alert", hidden: true });
  const submit = h("button", { type: "submit", class: "w-button w-button-primary" }, "Connect");

  const form = h(
    "form",
    { class: "w-connect-form", novalidate: true },
    h("label", { class: "w-field", for: "w-address" }, h("span", { class: "w-label" }, "Computer"), addressInput),
    h(
      "p",
      { class: "w-help", id: "w-address-help" },
      `Its full Tailscale name. Add :port if it doesn't use ${DEFAULT_PORT}.`,
    ),
    h("label", { class: "w-field", for: "w-code" }, h("span", { class: "w-label" }, "Pairing code"), codeInput),
    problem,
    submit,
  );

  const say = (text: string | null) => {
    problem.textContent = text ?? "";
    problem.hidden = !text;
  };

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    say(null);
    const parsed = parseAddress(addressInput.value);
    if (!parsed) {
      say("Enter the computer's full Tailscale name, such as mac-mini.tail1234.ts.net. An IP address can't be used, because the HTTPS certificate is for the name.");
      addressInput.focus();
      return;
    }
    const code = parseCode(codeInput.value);
    if (!code) {
      say("Enter the six digits Flick shows.");
      codeInput.focus();
      return;
    }
    submit.disabled = true;
    submit.textContent = "Connecting…";
    try {
      const hello = await Server.hello(parsed);
      const token = await Server.pair(parsed, code);
      onConnected({ address: parsed, token, name: hello.server_name });
    } catch (error) {
      if (error instanceof ServerError && error.status === 0) {
        say(
          `Couldn't reach ${parsed}. Check that this device is connected to Tailscale, that Flick is running on that computer with browsers allowed, and that the name is right. If your browser asked to look for devices on your local network, allow it.`,
        );
      } else if (error instanceof ServerError) {
        say(error.message);
      } else {
        say("Something went wrong. Try again.");
      }
      submit.disabled = false;
      submit.textContent = "Connect";
    }
  });

  root.replaceChildren(
    h(
      "main",
      { class: "w-connect", id: "main" },
      h(
        "div",
        { class: "w-connect-card" },
        h("img", { class: "w-connect-icon", src: "/images/flick-icon.svg", alt: "", width: 64, height: 64 }),
        h("h1", {}, "Watch your Flick library"),
        h(
          "p",
          { class: "w-lede" },
          "Play the videos on your computer from this browser. They stream straight from that computer over Tailscale; nothing is uploaded.",
        ),
        h(
          "ol",
          { class: "w-steps" },
          h("li", {}, "On the computer with your videos, open Flick's Settings, then Remote Libraries."),
          h("li", {}, "Turn on Share my library on Tailscale and Allow browsers."),
          h("li", {}, "Choose Show Pairing Code, and type the code below."),
        ),
        form,
        h(
          "p",
          { class: "w-fine" },
          "This device must be on the same Tailscale network. Get Flick at ",
          h("a", { href: "/" }, "flick.mohtasham.dev"),
          ".",
        ),
      ),
    ),
  );
  (address ? codeInput : addressInput).focus();
}
