// The screenshot tabs: click, or arrow keys, Home, and End, as in the WAI-ARIA
// tabs pattern. Without this script the first screenshot shows.

export function setUpTabs(): void {
  const tabs = Array.from(document.querySelectorAll<HTMLButtonElement>('[role="tab"]'));

  const select = (tab: HTMLButtonElement, focus: boolean) => {
    for (const t of tabs) {
      const on = t === tab;
      t.setAttribute("aria-selected", String(on));
      t.tabIndex = on ? 0 : -1;
      const panel = document.getElementById(t.getAttribute("aria-controls") ?? "");
      if (panel) panel.hidden = !on;
    }
    if (focus) tab.focus();
  };

  tabs.forEach((tab, i) => {
    tab.addEventListener("click", () => select(tab, false));
    tab.addEventListener("keydown", (event) => {
      const next =
        event.key === "ArrowRight" ? tabs[(i + 1) % tabs.length]
        : event.key === "ArrowLeft" ? tabs[(i - 1 + tabs.length) % tabs.length]
        : event.key === "Home" ? tabs[0]
        : event.key === "End" ? tabs[tabs.length - 1]
        : undefined;
      if (next) {
        event.preventDefault();
        select(next, true);
      }
    });
  });
}
